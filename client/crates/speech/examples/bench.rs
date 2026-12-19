//! Timing check: `cargo run --release -p easyprax-speech --example bench -- <model.bin> <clip.wav> [beam|greedy] [threads]`
//! (16-bit PCM WAV, any rate, mono or stereo). Prints load + transcription time and the text. Test audio only,
//! never real client recordings.

use std::sync::atomic::{AtomicBool, AtomicU32};
use std::sync::Arc;
use std::time::Instant;

use easyprax_speech::{resample, transcribe};

fn read_wav(path: &str) -> (Vec<f32>, u32) {
    let b = std::fs::read(path).expect("read wav");
    assert_eq!(&b[0..4], b"RIFF");
    let (mut pos, mut channels, mut rate, mut bits) = (12, 1u16, 16000u32, 16u16);
    loop {
        let id = &b[pos..pos + 4];
        let len = u32::from_le_bytes(b[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let body = &b[pos + 8..pos + 8 + len.min(b.len() - pos - 8)];
        if id == b"fmt " {
            channels = u16::from_le_bytes([body[2], body[3]]);
            rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
            bits = u16::from_le_bytes([body[14], body[15]]);
        } else if id == b"data" {
            assert_eq!(bits, 16, "16-bit PCM only");
            let ch = channels as usize;
            let s: Vec<f32> = body
                .chunks_exact(2 * ch)
                .map(|f| f.chunks_exact(2).map(|x| i16::from_le_bytes([x[0], x[1]]) as f32 / 32768.0).sum::<f32>() / ch as f32)
                .collect();
            return (s, rate);
        }
        pos += 8 + len + (len & 1);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (model, wav) = (&args[1], &args[2]);
    let beam = args.get(3).is_some_and(|a| a == "beam");
    let (samples, rate) = read_wav(wav);
    let t = Instant::now();
    let mono = resample::to_16k(&samples, rate);
    println!("audio {:.1} s at {rate} Hz, resample {:?}", samples.len() as f32 / rate as f32, t.elapsed());
    let threads = args.get(4).and_then(|t| t.parse().ok()).unwrap_or_else(transcribe::threads);
    let opts = transcribe::Options { beam, threads };
    println!("threads {}, beam {beam}", opts.threads);
    let t = Instant::now();
    let progress = Arc::new(AtomicU32::new(0));
    let p2 = progress.clone();
    let t0 = Instant::now();
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(5));
        eprintln!("  {:.0} s: {} %", t0.elapsed().as_secs_f32(), p2.load(std::sync::atomic::Ordering::Relaxed));
    });
    let text = transcribe::transcribe(model.as_ref(), &mono, &opts, progress, Arc::new(AtomicBool::new(false))).expect("transcribe");
    println!("load + transcribe {:.1} s", t.elapsed().as_secs_f32());
    println!("{text}");
}
