//! Mono audio at the device's rate → 16 kHz mono f32, which whisper expects. Speech needs nothing fancy: a
//! windowed-sinc low-pass at the new Nyquist frequency, evaluated at the output positions (no intermediate
//! buffers). The output is allocated once at its final size, so no copy of the audio is left behind in a
//! reallocated buffer.

use std::f64::consts::PI;

pub const WHISPER_RATE: u32 = 16_000;

/// Half-width of the filter in input samples at the lower of the two rates.
const TAPS: f64 = 16.0;

pub fn to_16k(input: &[f32], rate: u32) -> Vec<f32> {
    if rate == WHISPER_RATE || input.is_empty() {
        let mut out = Vec::with_capacity(input.len());
        out.extend_from_slice(input);
        return out;
    }
    let ratio = WHISPER_RATE as f64 / rate as f64; // < 1 when downsampling
    let cutoff = ratio.min(1.0); // relative to the input rate
    let half = (TAPS / cutoff).ceil() as i64;
    let out_len = ((input.len() as f64) * ratio).floor() as usize;
    let mut out = Vec::with_capacity(out_len);
    for n in 0..out_len {
        let centre = n as f64 / ratio;
        let c = centre.floor() as i64;
        let (mut acc, mut norm) = (0.0f64, 0.0f64);
        for k in (c - half + 1)..=(c + half) {
            if k < 0 || k as usize >= input.len() {
                continue;
            }
            let x = k as f64 - centre;
            let w = cutoff * sinc(cutoff * x) * blackman(x / (half as f64));
            acc += w * input[k as usize] as f64;
            norm += w;
        }
        out.push(if norm.abs() > 1e-9 { (acc / norm) as f32 } else { 0.0 });
    }
    out
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-9 {
        1.0
    } else {
        (PI * x).sin() / (PI * x)
    }
}

/// Blackman window on [-1, 1].
fn blackman(t: f64) -> f64 {
    if t.abs() >= 1.0 {
        return 0.0;
    }
    let u = (t + 1.0) / 2.0;
    0.42 - 0.5 * (2.0 * PI * u).cos() + 0.08 * (4.0 * PI * u).cos()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(freq: f64, rate: u32, secs: f64) -> Vec<f32> {
        (0..(rate as f64 * secs) as usize).map(|i| (2.0 * PI * freq * i as f64 / rate as f64).sin() as f32 * 0.5).collect()
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
    }

    #[test]
    fn keeps_speech_band_and_length() {
        for rate in [44_100, 48_000, 22_050, 8_000] {
            let out = to_16k(&tone(440.0, rate, 1.0), rate);
            assert!((out.len() as i64 - 16_000).abs() <= 1, "{rate}: {}", out.len());
            // a 440 Hz tone keeps its level (0.5 / sqrt 2)
            let level = rms(&out[1000..15000]);
            assert!((level - 0.3536).abs() < 0.01, "{rate}: {level}");
        }
    }

    #[test]
    fn removes_what_16k_cannot_hold() {
        // 12 kHz is above the 8 kHz Nyquist limit of the output: must not fold back as an audible tone
        let out = to_16k(&tone(12_000.0, 48_000, 1.0), 48_000);
        assert!(rms(&out[1000..15000]) < 0.02);
    }

    #[test]
    fn passes_16k_through() {
        let x = vec![0.1, -0.2, 0.3];
        assert_eq!(to_16k(&x, 16_000), x);
        assert!(to_16k(&[], 48_000).is_empty());
    }
}
