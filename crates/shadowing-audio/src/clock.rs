use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

/// Authoritative lock-free master clock shared between `cpal` audio playback,
/// video frame decoding, subtitle karaoke sync, and the live mic meter.
#[derive(Debug)]
pub struct AudioClock {
    position_ms: AtomicU64,
    is_playing: AtomicBool,
    is_paused: AtomicBool,
    is_recording: AtomicBool,
    mic_rms_bits: AtomicU32,
    take_progress_bits: AtomicU32,
}

impl Default for AudioClock {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioClock {
    /// Create a new clock initialized at `0 ms`.
    pub fn new() -> Self {
        Self {
            position_ms: AtomicU64::new(0),
            is_playing: AtomicBool::new(false),
            is_paused: AtomicBool::new(false),
            is_recording: AtomicBool::new(false),
            mic_rms_bits: AtomicU32::new(0),
            take_progress_bits: AtomicU32::new(f32::NAN.to_bits()),
        }
    }

    /// Current playback progress inside the trimmed user take (`0.0..=1.0`), if playing one.
    pub fn take_progress(&self) -> Option<f32> {
        let val = f32::from_bits(self.take_progress_bits.load(Ordering::Relaxed));
        val.is_finite().then(|| val.clamp(0.0, 1.0))
    }

    /// Update or clear playback progress inside the user take.
    pub fn set_take_progress(&self, progress: Option<f32>) {
        let bits = match progress {
            Some(p) if p.is_finite() => p.clamp(0.0, 1.0).to_bits(),
            _ => f32::NAN.to_bits(),
        };
        self.take_progress_bits.store(bits, Ordering::Relaxed);
    }

    /// Current playback cursor in source media milliseconds.
    pub fn position_ms(&self) -> u64 {
        self.position_ms.load(Ordering::Relaxed)
    }

    /// Update playback cursor in source media milliseconds.
    pub fn set_position_ms(&self, ms: u64) {
        self.position_ms.store(ms, Ordering::Relaxed);
    }

    /// Whether audio playback is currently active.
    pub fn is_playing(&self) -> bool {
        self.is_playing.load(Ordering::Acquire)
    }

    /// Update playback state flag.
    pub fn set_playing(&self, playing: bool) {
        self.is_playing.store(playing, Ordering::Release);
    }

    /// Whether audio playback is currently paused mid-clip.
    pub fn is_paused(&self) -> bool {
        self.is_paused.load(Ordering::Acquire)
    }

    /// Update paused state flag.
    pub fn set_paused(&self, paused: bool) {
        self.is_paused.store(paused, Ordering::Release);
    }

    /// Whether microphone recording is currently active.
    pub fn is_recording(&self) -> bool {
        self.is_recording.load(Ordering::Acquire)
    }

    /// Update recording state flag.
    pub fn set_recording(&self, recording: bool) {
        self.is_recording.store(recording, Ordering::Release);
    }

    /// Current normalized microphone RMS amplitude (`0.0..=1.0`).
    pub fn mic_rms(&self) -> f32 {
        let val = f32::from_bits(self.mic_rms_bits.load(Ordering::Relaxed));
        if val.is_finite() {
            val.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Update microphone RMS level.
    pub fn set_mic_rms(&self, rms: f32) {
        let clamped = if rms.is_finite() {
            rms.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.mic_rms_bits
            .store(clamped.to_bits(), Ordering::Relaxed);
    }
}

/// Map a stretched playback sample index back to the source media timestamp in milliseconds.
pub fn source_ms_for_playback_index(
    sample_idx: usize,
    sample_rate: u32,
    source_start_ms: u64,
    speed_rate: f32,
) -> u64 {
    if sample_rate == 0 {
        return source_start_ms;
    }
    let elapsed_playback_ms = (sample_idx as f64 * 1000.0) / f64::from(sample_rate);
    let elapsed_source_ms = (elapsed_playback_ms * f64::from(speed_rate))
        .round()
        .max(0.0) as u64;
    source_start_ms.saturating_add(elapsed_source_ms)
}

/// Linear-interpolation resampler for adapting between device hardware rates and 48 kHz internal WAVs.
pub fn resample_linear(samples: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if samples.is_empty() || src_rate == 0 || dst_rate == 0 || src_rate == dst_rate {
        return samples.to_vec();
    }

    let ratio = f64::from(src_rate) / f64::from(dst_rate);
    let dst_len = ((samples.len() as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(dst_len);

    for i in 0..dst_len {
        let src_pos = (i as f64) * ratio;
        let idx0 = src_pos.floor() as usize;
        let frac = (src_pos - idx0 as f64) as f32;
        let s0 = samples.get(idx0).copied().unwrap_or(0.0);
        let s1 = samples.get(idx0 + 1).copied().unwrap_or(s0);
        out.push(s0 + (s1 - s0) * frac);
    }

    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn source_clock_accounts_for_playback_speed() {
        // At 0.75x speed, 1000ms of playback advances 750ms in source media.
        let pos = source_ms_for_playback_index(48_000, 48_000, 2_000, 0.75);
        assert_eq!(pos, 2_750);
    }

    #[test]
    fn linear_resampler_scales_length_accurately() {
        let input = vec![0.5_f32; 44_100];
        let out = resample_linear(&input, 44_100, 48_000);
        assert_eq!(out.len(), 48_000);
        assert!((out[24_000] - 0.5).abs() < 1e-4);
    }

    #[test]
    fn take_progress_roundtrip() {
        let clock = AudioClock::new();
        assert_eq!(clock.take_progress(), None);
        clock.set_take_progress(Some(0.42));
        let p = clock.take_progress().expect("progress should be set");
        assert!((p - 0.42).abs() < 1e-5);
        clock.set_take_progress(None);
        assert_eq!(clock.take_progress(), None);
    }
}
