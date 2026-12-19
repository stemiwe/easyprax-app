//! Dictation for the session notes (speech to text), entirely on the device.
//!
//! - Audio comes from the microphone in Rust (`capture`), stays in memory, is resampled to 16 kHz (`resample`),
//!   transcribed by whisper.cpp (`transcribe`) and zeroized right after. Nothing is written to disk, nothing is
//!   sent anywhere; there is no cloud fallback.
//! - The model is not part of the installer: the user downloads it in Einstellungen → Sitzungen → Diktat (`models`: pinned
//!   URL and SHA-256). Without a model the UI shows no microphone buttons at all.
//!
//! The UI talks to this crate through `Dictation::dispatch` (commands `dictation_*`, see client/src/lib/api.ts),
//! routed by the Tauri shell. One recording at a time; the result is handed out once and then wiped.

pub mod capture;
pub mod models;
pub mod resample;
pub mod transcribe;

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::Serialize;
use serde_json::{json, Value};
use zeroize::Zeroize;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SpeechError {
    pub code: String,
    pub message: String,
}

impl SpeechError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        SpeechError { code: code.into(), message: message.into() }
    }
}

impl std::fmt::Display for SpeechError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

/// Below this peak the whole recording counts as silence (muted or blocked microphone).
const SILENCE: f32 = 0.005;
/// Shorter recordings are not worth transcribing.
const MIN_SECONDS: f32 = 0.5;

enum Phase {
    Idle,
    Recording(capture::Recording),
    /// `progress` and `cancel` belong to this one job: a cancelled job that finishes late cannot touch a newer one.
    Transcribing { started: Instant, audio_secs: f32, progress: Arc<AtomicU32>, cancel: Arc<AtomicBool> },
    Done(String),
    Failed(SpeechError),
}

#[derive(Default)]
struct Download {
    model: Option<&'static str>,
    downloaded: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    error: String,
    running: bool,
}

struct Counter(Arc<AtomicU64>);

impl models::Progress for Counter {
    fn set(&self, downloaded: u64) {
        self.0.store(downloaded, Ordering::Relaxed);
    }
}

pub struct Dictation {
    dir: PathBuf,
    phase: Mutex<Phase>,
    download: Mutex<Download>,
    /// Models whose SHA-256 was checked in this run.
    verified: Mutex<HashSet<&'static str>>,
}

impl Dictation {
    /// `data_dir` = the app's data dir; models go to `<data_dir>/dictation/`.
    pub fn new(data_dir: impl Into<PathBuf>) -> Arc<Self> {
        let dir = data_dir.into().join("dictation");
        // leftovers of an interrupted download
        if let Ok(entries) = fs::read_dir(&dir) {
            for e in entries.flatten() {
                if e.path().extension().is_some_and(|x| x == "part") {
                    let _ = fs::remove_file(e.path());
                }
            }
        }
        Arc::new(Dictation {
            dir,
            phase: Mutex::new(Phase::Idle),
            download: Mutex::new(Download::default()),
            verified: Mutex::new(HashSet::new()),
        })
    }

    pub fn dispatch(self: &Arc<Self>, cmd: &str, args: &Value) -> Result<Value, SpeechError> {
        let model_arg = || args.get("model").and_then(Value::as_str).unwrap_or("");
        match cmd {
            "dictation_models" => Ok(self.models()),
            "dictation_download" => self.start_download(model_arg()).map(|_| self.models()),
            "dictation_download_cancel" => {
                self.download.lock().unwrap().cancel.store(true, Ordering::Relaxed);
                Ok(self.models())
            }
            "dictation_delete" => self.delete(model_arg()).map(|_| self.models()),
            "dictation_select" => self.select(model_arg()).map(|_| self.models()),
            "dictation_start" => self.start().map(|_| self.state()),
            "dictation_stop" => self.stop().map(|_| self.state()),
            "dictation_cancel" => {
                self.cancel();
                Ok(self.state())
            }
            "dictation_state" => Ok(self.state()),
            _ => Err(SpeechError::new("invalid", format!("Unbekannter Befehl: {cmd}"))),
        }
    }

    /// Whether a recording or transcription is under way (the shell cancels it when the vault locks).
    pub fn busy(&self) -> bool {
        matches!(*self.phase.lock().unwrap(), Phase::Recording(_) | Phase::Transcribing { .. })
    }

    // ---------- models ----------

    fn selected_file(&self) -> PathBuf {
        self.dir.join("selected")
    }

    /// The model used for dictation: the chosen one if installed, else the first installed one.
    pub fn active_model(&self) -> Option<&'static models::Model> {
        let chosen = fs::read_to_string(self.selected_file()).ok();
        let installed = |m: &&models::Model| models::installed(&self.dir, m);
        chosen
            .and_then(|id| models::MODELS.iter().find(|m| m.id == id.trim()))
            .filter(installed)
            .or_else(|| models::MODELS.iter().find(installed))
    }

    fn models(&self) -> Value {
        let d = self.download.lock().unwrap();
        let active = self.active_model().map(|m| m.id);
        let list: Vec<Value> = models::MODELS
            .iter()
            .map(|m| {
                json!({
                    "id": m.id, "label": m.label, "description": m.description, "size": m.size,
                    "installed": models::installed(&self.dir, m), "active": active == Some(m.id),
                })
            })
            .collect();
        json!({
            "models": list,
            "active": active,
            "download": {
                "model": d.model,
                "running": d.running,
                "downloaded": d.downloaded.load(Ordering::Relaxed),
                "total": d.model.and_then(|id| models::find(id).ok()).map(|m| m.size),
                "error": d.error,
            },
            "cpu_supported": transcribe::cpu_supported(),
        })
    }

    fn start_download(self: &Arc<Self>, id: &str) -> Result<(), SpeechError> {
        let model = models::find(id)?;
        let mut d = self.download.lock().unwrap();
        if d.running {
            return Err(SpeechError::new("busy", "Es läuft schon ein Download."));
        }
        if models::installed(&self.dir, model) {
            return Ok(());
        }
        *d = Download { model: Some(model.id), running: true, ..Default::default() };
        let (counter, cancel, me) = (d.downloaded.clone(), d.cancel.clone(), self.clone());
        std::thread::Builder::new()
            .name("dictation-download".into())
            .spawn(move || {
                let result = models::download(&me.dir, model, &Counter(counter), &cancel);
                let mut d = me.download.lock().unwrap();
                d.running = false;
                match result {
                    Ok(()) => {
                        me.verified.lock().unwrap().insert(model.id);
                    }
                    Err(e) if e.code == "cancelled" => d.model = None,
                    Err(e) => d.error = e.message,
                }
            })
            .map_err(|e| SpeechError::new("internal", format!("Interner Fehler: {e}")))?;
        Ok(())
    }

    fn delete(&self, id: &str) -> Result<(), SpeechError> {
        let model = models::find(id)?;
        if self.busy() {
            return Err(SpeechError::new("busy", "Während eines Diktats lässt sich das Modell nicht entfernen."));
        }
        let d = self.download.lock().unwrap();
        if d.running && d.model == Some(model.id) {
            return Err(SpeechError::new("busy", "Dieses Modell wird gerade heruntergeladen."));
        }
        match fs::remove_file(models::path(&self.dir, model)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(SpeechError::new("io", format!("Das Modell lässt sich nicht löschen: {e}"))),
        }
        self.verified.lock().unwrap().remove(model.id);
        Ok(())
    }

    fn select(&self, id: &str) -> Result<(), SpeechError> {
        let model = models::find(id)?;
        if !models::installed(&self.dir, model) {
            return Err(SpeechError::new("no_model", "Dieses Modell ist nicht heruntergeladen."));
        }
        fs::create_dir_all(&self.dir)
            .and_then(|_| fs::write(self.selected_file(), model.id))
            .map_err(|e| SpeechError::new("io", format!("Die Auswahl lässt sich nicht speichern: {e}")))
    }

    // ---------- recording ----------

    fn start(&self) -> Result<(), SpeechError> {
        if self.active_model().is_none() {
            return Err(SpeechError::new("no_model", "Für das Diktat fehlt das Sprachmodell (Einstellungen → Sitzungen → Diktat)."));
        }
        if !transcribe::cpu_supported() {
            return Err(SpeechError::new("cpu", "Dieser Prozessor ist für das Diktat zu alt (AVX2 fehlt)."));
        }
        let mut phase = self.phase.lock().unwrap();
        if matches!(*phase, Phase::Recording(_) | Phase::Transcribing { .. }) {
            return Err(SpeechError::new("busy", "Es läuft schon ein Diktat."));
        }
        if let Phase::Done(text) = &mut *phase {
            text.zeroize();
        }
        *phase = Phase::Recording(capture::Recording::start()?);
        Ok(())
    }

    /// Ends the recording and starts the transcription in the background; poll `dictation_state`.
    fn stop(self: &Arc<Self>) -> Result<(), SpeechError> {
        let mut phase = self.phase.lock().unwrap();
        let Phase::Recording(_) = &*phase else {
            return Err(SpeechError::new("not_recording", "Es läuft keine Aufnahme."));
        };
        let Phase::Recording(rec) = std::mem::replace(&mut *phase, Phase::Idle) else { unreachable!() };
        let (audio, peak) = match rec.stop() {
            Ok(x) => x,
            Err(e) => {
                *phase = Phase::Failed(e);
                return Ok(());
            }
        };
        let secs = audio.samples.len() as f32 / audio.rate.max(1) as f32;
        if secs < MIN_SECONDS {
            *phase = Phase::Failed(SpeechError::new("too_short", "Die Aufnahme war zu kurz."));
            return Ok(());
        }
        if peak < SILENCE {
            *phase = Phase::Failed(SpeechError::new(
                "silent",
                "Es kam kein Ton an. Ist das Mikrofon stummgeschaltet oder in den Systemeinstellungen gesperrt?",
            ));
            return Ok(());
        }
        let Some(model) = self.active_model() else {
            *phase = Phase::Failed(SpeechError::new("no_model", "Das Sprachmodell wurde inzwischen entfernt."));
            return Ok(());
        };
        let (progress, cancel) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicBool::new(false)));
        *phase = Phase::Transcribing { started: Instant::now(), audio_secs: secs, progress: progress.clone(), cancel: cancel.clone() };
        drop(phase);
        let me = self.clone();
        std::thread::Builder::new()
            .name("dictation-whisper".into())
            .spawn(move || {
                let result = me.run(model, audio, progress, cancel.clone());
                let mut phase = me.phase.lock().unwrap();
                // a cancel in between already set Idle (or a newer job runs): then the text is wiped, not shown
                if matches!(&*phase, Phase::Transcribing { cancel: c, .. } if Arc::ptr_eq(c, &cancel)) {
                    *phase = match result {
                        Ok(t) if t.is_empty() => Phase::Failed(SpeechError::new("empty", "Es wurde kein Text erkannt.")),
                        Ok(t) => Phase::Done(t),
                        Err(e) => Phase::Failed(e),
                    };
                } else if let Ok(mut t) = result {
                    t.zeroize();
                }
            })
            .map_err(|e| SpeechError::new("internal", format!("Interner Fehler: {e}")))?;
        Ok(())
    }

    fn run(&self, model: &'static models::Model, audio: capture::Audio, progress: Arc<AtomicU32>, cancel: Arc<AtomicBool>) -> Result<String, SpeechError> {
        if !self.verified.lock().unwrap().contains(model.id) {
            models::verify(&self.dir, model)?;
            self.verified.lock().unwrap().insert(model.id);
        }
        let mono16 = capture::Audio { samples: resample::to_16k(&audio.samples, audio.rate), rate: resample::WHISPER_RATE };
        drop(audio); // zeroized
        let opts = transcribe::Options::default();
        let result = transcribe::transcribe(&models::path(&self.dir, model), &mono16.samples, &opts, progress, cancel);
        drop(mono16); // zeroized
        result
    }

    /// Stops whatever runs and wipes audio and text.
    pub fn cancel(&self) {
        let mut phase = self.phase.lock().unwrap();
        match &mut *phase {
            Phase::Done(text) => text.zeroize(),
            Phase::Transcribing { cancel, .. } => cancel.store(true, Ordering::Relaxed),
            _ => {}
        }
        // dropping a Recording stops the stream and zeroizes its buffer
        *phase = Phase::Idle;
    }

    /// `{phase, elapsed_ms, level, progress, text, error}`; "done" and "error" are handed out once, then idle.
    fn state(&self) -> Value {
        let mut phase = self.phase.lock().unwrap();
        match &*phase {
            Phase::Idle => json!({ "phase": "idle" }),
            Phase::Recording(rec) => {
                let (level, full, error) = rec.meter();
                json!({
                    "phase": "recording",
                    "elapsed_ms": rec.elapsed().as_millis() as u64,
                    "level": level,
                    "full": full,
                    "max_seconds": capture::MAX_SECONDS,
                    "error": error.unwrap_or_default(),
                })
            }
            Phase::Transcribing { started, audio_secs, progress, .. } => json!({
                "phase": "transcribing",
                "elapsed_ms": started.elapsed().as_millis() as u64,
                "audio_seconds": audio_secs,
                "progress": progress.load(Ordering::Relaxed),
            }),
            Phase::Done(_) | Phase::Failed(_) => {
                let out = match std::mem::replace(&mut *phase, Phase::Idle) {
                    Phase::Done(mut text) => {
                        let v = json!({ "phase": "done", "text": text });
                        text.zeroize();
                        v
                    }
                    Phase::Failed(e) => json!({ "phase": "error", "code": e.code, "error": e.message }),
                    _ => unreachable!(),
                };
                out
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_model_nothing_starts() {
        let dir = tempfile::tempdir().unwrap();
        let d = Dictation::new(dir.path());
        let m = d.dispatch("dictation_models", &json!({})).unwrap();
        assert_eq!(m["active"], Value::Null);
        assert_eq!(m["models"][0]["installed"], false);
        assert_eq!(d.dispatch("dictation_start", &json!({})).unwrap_err().code, "no_model");
        assert_eq!(d.dispatch("dictation_stop", &json!({})).unwrap_err().code, "not_recording");
        assert_eq!(d.dispatch("dictation_state", &json!({})).unwrap()["phase"], "idle");
        assert_eq!(d.dispatch("dictation_select", &json!({"model": "small"})).unwrap_err().code, "no_model");
        assert_eq!(d.dispatch("dictation_download", &json!({"model": "huge"})).unwrap_err().code, "invalid");
        assert!(d.dispatch("dictation_delete", &json!({"model": "small"})).is_ok());
    }

    #[test]
    fn active_model_follows_selection_and_files() {
        let dir = tempfile::tempdir().unwrap();
        let d = Dictation::new(dir.path());
        let mdir = dir.path().join("dictation");
        fs::create_dir_all(&mdir).unwrap();
        // a stray partial download is cleaned up on start
        fs::write(mdir.join("ggml-small.bin.part"), b"x").unwrap();
        let d2 = Dictation::new(dir.path());
        assert!(!mdir.join("ggml-small.bin.part").exists());
        drop(d2);
        // "installed" = right size; a sparse file of that size stands in for the model
        let medium = models::find("medium").unwrap();
        fs::File::create(models::path(&mdir, medium)).unwrap().set_len(medium.size).unwrap();
        assert_eq!(d.active_model().unwrap().id, "medium");
        let small = models::find("small").unwrap();
        fs::File::create(models::path(&mdir, small)).unwrap().set_len(small.size).unwrap();
        assert_eq!(d.active_model().unwrap().id, "small");
        d.dispatch("dictation_select", &json!({"model": "medium"})).unwrap();
        assert_eq!(d.active_model().unwrap().id, "medium");
        d.dispatch("dictation_delete", &json!({"model": "medium"})).unwrap();
        assert_eq!(d.active_model().unwrap().id, "small");
        // the fake model fails the hash check before first use and is removed
        assert_eq!(models::verify(&mdir, small).unwrap_err().code, "bad_model");
        assert!(d.active_model().is_none());
    }
}
