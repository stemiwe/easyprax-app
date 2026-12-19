//! Microphone capture in Rust (cpal: ALSA on Linux, which PipeWire/PulseAudio serve; WASAPI on Windows), not in
//! the webview: WebKitGTK only grants getUserMedia with media streams switched on, a permission handler and a
//! GStreamer audio source in the bundle, and the audio would then pass through JavaScript, where it cannot be
//! wiped. Here the samples go straight from the driver callback into one preallocated buffer that is zeroized
//! when the recording ends.
//!
//! The stream lives on its own thread (cpal streams are not `Send` on every platform); `Recording::stop` ends
//! that thread and hands back the samples (mono, device rate).

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};
use zeroize::Zeroize;

use crate::SpeechError;

/// Longest recording; the buffer for it is reserved up front (virtual memory: pages are only used once written).
pub const MAX_SECONDS: u32 = 15 * 60;

/// The audio of one recording. Zeroized on drop.
pub struct Audio {
    pub samples: Vec<f32>,
    pub rate: u32,
}

impl Drop for Audio {
    fn drop(&mut self) {
        self.samples.zeroize();
    }
}

struct Shared {
    audio: Audio,
    channels: usize,
    capacity: usize,
    /// Peak of the most recent callback (0..1), for the level meter.
    level: f32,
    /// Highest peak of the whole recording: a silent recording means a muted or blocked microphone.
    peak: f32,
    full: bool,
    error: Option<String>,
}

pub struct Recording {
    shared: Arc<Mutex<Shared>>,
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
    started: Instant,
}

fn no_mic(detail: impl std::fmt::Display) -> SpeechError {
    SpeechError::new("no_microphone", format!("Kein Mikrofon gefunden oder es lässt sich nicht öffnen ({detail}). Ist eines angeschlossen und in den Systemeinstellungen freigegeben?"))
}

impl Recording {
    /// Opens the default input device and starts recording; returns once the stream runs (or failed to start).
    pub fn start() -> Result<Recording, SpeechError> {
        let (ready_tx, ready_rx) = mpsc::channel::<Result<Arc<Mutex<Shared>>, SpeechError>>();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("dictation-capture".into())
            .spawn(move || {
                let stream = match open() {
                    Ok((stream, shared)) => {
                        let _ = ready_tx.send(Ok(shared));
                        stream
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                // wait for stop (or the Recording being dropped)
                let _ = stop_rx.recv();
                drop(stream);
            })
            .map_err(|e| SpeechError::new("internal", format!("Interner Fehler: {e}")))?;
        let shared = match ready_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(shared)) => shared,
            Ok(Err(e)) => {
                let _ = thread.join();
                return Err(e);
            }
            Err(_) => return Err(no_mic("keine Antwort vom Audiosystem")),
        };
        Ok(Recording { shared, stop: Some(stop_tx), thread: Some(thread), started: Instant::now() })
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    /// Current level (0..1) and whether the maximum length has been reached.
    pub fn meter(&self) -> (f32, bool, Option<String>) {
        let s = self.shared.lock().unwrap();
        (s.level, s.full, s.error.clone())
    }

    /// Ends the stream and returns the audio and its overall peak.
    pub fn stop(mut self) -> Result<(Audio, f32), SpeechError> {
        self.finish();
        let mut s = self.shared.lock().unwrap();
        if let Some(e) = s.error.take() {
            if s.audio.samples.is_empty() {
                return Err(no_mic(e));
            }
        }
        let rate = s.audio.rate;
        let audio = std::mem::replace(&mut s.audio, Audio { samples: Vec::new(), rate });
        Ok((audio, s.peak))
    }

    fn finish(&mut self) {
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        // cancel: stop the stream; the buffer is zeroized when `Shared` (holding `Audio`) goes
        self.finish();
    }
}

fn open() -> Result<(cpal::Stream, Arc<Mutex<Shared>>), SpeechError> {
    let host = cpal::default_host();
    let device = host.default_input_device().ok_or_else(|| no_mic("kein Eingabegerät"))?;
    let config = device.default_input_config().map_err(no_mic)?;
    let rate = config.sample_rate();
    let channels = config.channels().max(1) as usize;
    let capacity = rate as usize * MAX_SECONDS as usize;
    let shared = Arc::new(Mutex::new(Shared {
        audio: Audio { samples: Vec::with_capacity(capacity), rate },
        channels,
        capacity,
        level: 0.0,
        peak: 0.0,
        full: false,
        error: None,
    }));
    let format = config.sample_format();
    let cfg: cpal::StreamConfig = config.into();
    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, cfg, shared.clone()),
        SampleFormat::I16 => build::<i16>(&device, cfg, shared.clone()),
        SampleFormat::I32 => build::<i32>(&device, cfg, shared.clone()),
        SampleFormat::U16 => build::<u16>(&device, cfg, shared.clone()),
        SampleFormat::I8 => build::<i8>(&device, cfg, shared.clone()),
        SampleFormat::U8 => build::<u8>(&device, cfg, shared.clone()),
        SampleFormat::F64 => build::<f64>(&device, cfg, shared.clone()),
        other => return Err(no_mic(format!("Format {other} wird nicht unterstützt"))),
    }?;
    stream.play().map_err(no_mic)?;
    Ok((stream, shared))
}

fn build<T>(device: &cpal::Device, cfg: cpal::StreamConfig, shared: Arc<Mutex<Shared>>) -> Result<cpal::Stream, SpeechError>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let errors = shared.clone();
    device
        .build_input_stream::<T, _, _>(
            cfg,
            move |data: &[T], _| push(&shared, data),
            move |e| {
                if let Ok(mut s) = errors.lock() {
                    s.error.get_or_insert_with(|| e.to_string());
                }
            },
            None,
        )
        .map_err(no_mic)
}

/// Driver callback: downmix to mono and append, never past the reserved capacity (no reallocation, so no stray
/// copy of the audio stays behind in freed memory).
fn push<T>(shared: &Mutex<Shared>, data: &[T])
where
    T: Sample,
    f32: FromSample<T>,
{
    let Ok(mut s) = shared.lock() else { return };
    let ch = s.channels;
    let room = s.capacity - s.audio.samples.len();
    let mut level = 0.0f32;
    for (i, frame) in data.chunks_exact(ch).enumerate() {
        if i >= room {
            s.full = true;
            break;
        }
        let v = frame.iter().map(|x| f32::from_sample(*x)).sum::<f32>() / ch as f32;
        level = level.max(v.abs());
        s.audio.samples.push(v);
    }
    s.level = level;
    s.peak = s.peak.max(level);
}
