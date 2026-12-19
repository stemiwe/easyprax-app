//! The whisper models the app offers: pinned download URL (one fixed commit of the official whisper.cpp model
//! repository) and pinned SHA-256. Nothing is bundled; a model is downloaded only when the user asks for it in
//! Einstellungen → Sitzungen → Diktat, verified before it is ever renamed into place, and verified again once per app run
//! before its first use.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::SpeechError;

/// Commit of https://huggingface.co/ggerganov/whisper.cpp the files below are taken from (2024-10-29).
const REPO: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Model {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub file: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

impl Model {
    pub fn url(&self) -> String {
        format!("{REPO}/{}", self.file)
    }
}

/// The first one is the default.
pub const MODELS: &[Model] = &[
    Model {
        id: "small",
        label: "Standard (small)",
        description: "Gute Erkennung, auch auf älteren Laptops in vertretbarer Zeit.",
        file: "ggml-small.bin",
        size: 487_601_967,
        sha256: "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
    },
    Model {
        id: "medium",
        label: "Genauer (medium)",
        description: "Weniger Fehler bei Fachbegriffen, braucht aber etwa dreimal so lange.",
        file: "ggml-medium-q5_0.bin",
        size: 539_212_467,
        sha256: "19fea4b380c3a618ec4723c3eef2eb785ffba0d0538cf43f8f235e7b3b34220f",
    },
];

pub fn find(id: &str) -> Result<&'static Model, SpeechError> {
    MODELS.iter().find(|m| m.id == id).ok_or_else(|| SpeechError::new("invalid", format!("Unbekanntes Modell „{id}“.")))
}

pub fn path(dir: &Path, model: &Model) -> PathBuf {
    dir.join(model.file)
}

/// Installed = the file is there with the expected size (the hash is checked before first use).
pub fn installed(dir: &Path, model: &Model) -> bool {
    fs::metadata(path(dir, model)).map(|m| m.is_file() && m.len() == model.size).unwrap_or(false)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// SHA-256 of a file, streamed.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

/// Progress of a running download, shared with the status command.
pub trait Progress: Send + Sync {
    fn set(&self, downloaded: u64);
}

fn http() -> Result<reqwest::blocking::Client, SpeechError> {
    let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|e| SpeechError::new("internal", format!("Interner Fehler: TLS ({e})")))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    reqwest::blocking::Client::builder()
        .tls_backend_preconfigured(tls)
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        // blocking reqwest applies this to each read of the body, not to the whole download (~500 MB may take
        // long on a slow line); a stalled connection ends after 60 s
        .timeout(Duration::from_secs(60))
        .user_agent(concat!("easyprax/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| SpeechError::new("internal", format!("Interner Fehler: HTTP-Client ({e})")))
}

/// Downloads `model` into `dir`: to `<file>.part`, hashed while it streams, renamed into place only when size and
/// SHA-256 match. `cancel` stops it (the partial file is removed).
pub fn download(dir: &Path, model: &Model, progress: &dyn Progress, cancel: &AtomicBool) -> Result<(), SpeechError> {
    fs::create_dir_all(dir).map_err(|e| SpeechError::new("io", format!("Der Ordner für das Modell lässt sich nicht anlegen: {e}")))?;
    let part = dir.join(format!("{}.part", model.file));
    let result = fetch(&part, model, progress, cancel);
    if result.is_err() {
        let _ = fs::remove_file(&part);
        return result;
    }
    fs::rename(&part, path(dir, model)).map_err(|e| SpeechError::new("io", format!("Das Modell lässt sich nicht speichern: {e}")))
}

fn fetch(part: &Path, model: &Model, progress: &dyn Progress, cancel: &AtomicBool) -> Result<(), SpeechError> {
    let offline = |e: reqwest::Error| SpeechError::new("offline", format!("Der Download-Server ist nicht erreichbar (offline?): {e}"));
    let mut resp = http()?.get(model.url()).send().map_err(offline)?;
    if !resp.status().is_success() {
        return Err(SpeechError::new("download_failed", format!("Der Download ist fehlgeschlagen (HTTP {}).", resp.status().as_u16())));
    }
    let mut out = File::create(part).map_err(|e| SpeechError::new("io", format!("Das Modell lässt sich nicht speichern: {e}")))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut done: u64 = 0;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(SpeechError::new("cancelled", "Download abgebrochen."));
        }
        let n = resp.read(&mut buf).map_err(|e| SpeechError::new("offline", format!("Die Verbindung ist abgebrochen: {e}")))?;
        if n == 0 {
            break;
        }
        done += n as u64;
        if done > model.size {
            return Err(SpeechError::new("bad_model", "Die heruntergeladene Datei ist größer als erwartet; sie wurde verworfen."));
        }
        h.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(|e| SpeechError::new("io", format!("Das Modell lässt sich nicht speichern (Speicherplatz?): {e}")))?;
        progress.set(done);
    }
    out.sync_all().map_err(|e| SpeechError::new("io", format!("Das Modell lässt sich nicht speichern: {e}")))?;
    if done != model.size || hex(&h.finalize()) != model.sha256 {
        return Err(SpeechError::new("bad_model", "Die heruntergeladene Datei ist beschädigt oder nicht die erwartete (Prüfsumme falsch); sie wurde verworfen."));
    }
    Ok(())
}

/// Full check before use: size and SHA-256. A file that fails is deleted, so the user can download it again.
pub fn verify(dir: &Path, model: &Model) -> Result<(), SpeechError> {
    let p = path(dir, model);
    let ok = installed(dir, model) && sha256_file(&p).map(|h| h == model.sha256).unwrap_or(false);
    if ok {
        return Ok(());
    }
    let _ = fs::remove_file(&p);
    Err(SpeechError::new("bad_model", "Das Sprachmodell ist beschädigt und wurde entfernt. Bitte unter Einstellungen → Sitzungen → Diktat neu herunterladen."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_is_pinned() {
        for m in MODELS {
            assert_eq!(m.sha256.len(), 64);
            assert!(m.url().starts_with("https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c"));
            assert!(!m.url().contains("/main/"));
        }
        assert_eq!(find("small").unwrap().file, "ggml-small.bin");
        assert!(find("large").is_err());
    }

    #[test]
    fn verify_deletes_a_wrong_file() {
        let dir = tempfile::tempdir().unwrap();
        let m = &MODELS[0];
        fs::write(path(dir.path(), m), b"not a model").unwrap();
        assert!(!installed(dir.path(), m));
        assert_eq!(verify(dir.path(), m).unwrap_err().code, "bad_model");
        assert!(!path(dir.path(), m).exists());
    }

    #[test]
    fn hashes_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x");
        fs::write(&p, b"abc").unwrap();
        assert_eq!(sha256_file(&p).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
