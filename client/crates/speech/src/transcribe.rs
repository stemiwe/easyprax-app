//! whisper.cpp on the CPU, German forced (no language detection). Runs on the calling thread.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Once};

use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use crate::SpeechError;

static LOG_HOOKS: Once = Once::new();

/// whisper.cpp needs AVX2/FMA/F16C here: the build targets that baseline (see .cargo/config.toml), and running
/// it on an older CPU would crash the whole app instead of failing politely.
pub fn cpu_supported() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma") && std::is_x86_feature_detected!("f16c")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        true
    }
}

/// At most 4 threads (whisper.cpp's own default): its worker threads spin at every step, so more threads than
/// free cores make it much slower, not faster (measured on hugobox under load: 4 threads slower than 1).
pub fn threads() -> i32 {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 4) as i32
}

pub struct Options {
    /// Beam search (5) is a little more accurate and about twice as slow as greedy decoding.
    pub beam: bool,
    pub threads: i32,
}

impl Default for Options {
    fn default() -> Self {
        Options { beam: false, threads: threads() }
    }
}

/// Transcribes 16 kHz mono audio. `progress` gets 0..=100; `cancel` aborts.
pub fn transcribe(model: &Path, audio: &[f32], opts: &Options, progress: Arc<AtomicU32>, cancel: Arc<AtomicBool>) -> Result<String, SpeechError> {
    if !cpu_supported() {
        return Err(SpeechError::new("cpu", "Dieser Prozessor ist für das Diktat zu alt (AVX2 fehlt)."));
    }
    // whisper.cpp logs to stderr by default; route it into the (silent) `log` facade instead
    LOG_HOOKS.call_once(whisper_rs::install_logging_hooks);
    let path = model.to_str().ok_or_else(|| SpeechError::new("io", "Ungültiger Pfad zum Sprachmodell."))?;
    let ctx = WhisperContext::new_with_params(path, WhisperContextParameters::default())
        .map_err(|e| SpeechError::new("bad_model", format!("Das Sprachmodell lässt sich nicht laden: {e}")))?;
    let mut state = ctx.create_state().map_err(|e| SpeechError::new("internal", format!("Interner Fehler (Whisper): {e}")))?;

    let strategy = if opts.beam {
        SamplingStrategy::BeamSearch { beam_size: 5, patience: -1.0 }
    } else {
        SamplingStrategy::Greedy { best_of: 1 }
    };
    let mut params = FullParams::new(strategy);
    params.set_language(Some("de"));
    params.set_detect_language(false);
    params.set_translate(false);
    params.set_n_threads(opts.threads);
    params.set_no_timestamps(true);
    params.set_print_special(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    params.set_suppress_nst(true);
    // A hint for punctuation and spelling style (a prompt, not audio; whisper continues in this style).
    params.set_initial_prompt("Sitzungsnotizen einer psychotherapeutischen Praxis, in ganzen Sätzen mit Satzzeichen.");
    params.set_progress_callback_safe(move |p: i32| progress.store(p.clamp(0, 100) as u32, Ordering::Relaxed));
    // whisper-rs calls the abort trampoline with `F` = the type given here, so it must be the boxed closure
    // itself (see set_abort_callback_safe).
    let abort: Box<dyn FnMut() -> bool> = Box::new(move || cancel.load(Ordering::Relaxed));
    params.set_abort_callback_safe(abort);

    state.full(params, audio).map_err(|e| SpeechError::new("transcribe_failed", format!("Die Transkription ist fehlgeschlagen: {e}")))?;
    let mut text = String::new();
    for seg in state.as_iter() {
        let s = seg.to_str_lossy().map_err(|e| SpeechError::new("transcribe_failed", format!("Die Transkription ist fehlgeschlagen: {e}")))?;
        text.push_str(&s);
    }
    Ok(clean(&text))
}

/// whisper marks silence and noise with bracketed tags ("[Musik]", "(Stille)", "*Husten*"); none of that belongs
/// in a note. Whitespace is collapsed.
pub fn clean(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut skip: Option<char> = None;
    for c in raw.chars() {
        match (skip, c) {
            (None, '[') => skip = Some(']'),
            (None, '(') if looks_like_tag(raw) => skip = Some(')'),
            (Some(end), c) if c == end => skip = None,
            (Some(_), _) => {}
            (None, c) => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Round brackets are only dropped when the whole output is such a tag (e.g. "(Stille)"); in real dictation
/// they are content.
fn looks_like_tag(raw: &str) -> bool {
    let t = raw.trim();
    t.starts_with('(') && t.ends_with(')') && !t[1..t.len() - 1].contains(['(', ')'])
}

#[cfg(test)]
mod tests {
    use super::clean;

    #[test]
    fn drops_noise_tags() {
        assert_eq!(clean(" [Musik] Guten Tag.  Wie geht es? [Lachen]"), "Guten Tag. Wie geht es?");
        assert_eq!(clean(" (Stille) "), "");
        assert_eq!(clean(" Sie sagt (leise), es gehe besser."), "Sie sagt (leise), es gehe besser.");
    }
}
