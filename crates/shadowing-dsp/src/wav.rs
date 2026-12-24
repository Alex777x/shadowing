use std::path::Path;

use hound::{SampleFormat, WavReader, WavSpec, WavWriter};

use crate::error::{DspError, DspResult};

/// Normalized mono PCM audio buffer in `[-1.0, 1.0]`.
#[derive(Debug, Clone)]
pub struct MonoAudio {
    /// Interleaved-free mono PCM samples.
    pub samples: Vec<f32>,
    /// Sample rate in Hz (e.g. `48_000` or `16_000`).
    pub sample_rate: u32,
}

impl MonoAudio {
    /// Create a new mono audio buffer after validating sample rate.
    pub fn new(samples: Vec<f32>, sample_rate: u32) -> DspResult<Self> {
        if sample_rate == 0 {
            return Err(DspError::InvalidAudio(
                "sample rate must be greater than zero".to_string(),
            ));
        }
        Ok(Self {
            samples,
            sample_rate,
        })
    }

    /// Total duration in milliseconds.
    pub fn duration_ms(&self) -> u64 {
        if self.sample_rate == 0 {
            return 0;
        }
        (self.samples.len() as u64).saturating_mul(1000) / u64::from(self.sample_rate)
    }

    /// Slice a time range `[start_ms, end_ms]` safely, clamping to buffer bounds.
    pub fn slice_ms(&self, start_ms: u64, end_ms: u64) -> Self {
        let start_idx = ((start_ms.saturating_mul(u64::from(self.sample_rate))) / 1000) as usize;
        let end_idx = ((end_ms.saturating_mul(u64::from(self.sample_rate))) / 1000) as usize;
        let clamped_start = start_idx.min(self.samples.len());
        let clamped_end = end_idx.clamp(clamped_start, self.samples.len());
        Self {
            samples: self.samples[clamped_start..clamped_end].to_vec(),
            sample_rate: self.sample_rate,
        }
    }
}

/// Maximum supported WAV sample count (2 hours mono at 48 kHz).
const MAX_WAV_SAMPLES: usize = 48_000 * 7_200;
/// Cap initial `Vec::with_capacity` so crafted headers cannot trigger OOM allocations.
const MAX_PREALLOC_SAMPLES: usize = 1_048_576;

/// Load a WAV file from disk, downmixing channels to mono `f32` with bounded allocation
/// and non-finite sample sanitization.
pub fn read_wav(path: &Path) -> DspResult<MonoAudio> {
    let meta = std::fs::metadata(path).map_err(|e| DspError::Wav(hound::Error::IoError(e)))?;
    if !meta.is_file() {
        return Err(DspError::InvalidAudio(format!(
            "WAV path is not a regular file: {}",
            path.display()
        )));
    }
    let file_len = meta.len();

    let reader = WavReader::open(path)?;
    let spec = reader.spec();
    let channels = usize::from(spec.channels.max(1));
    let sample_rate = spec.sample_rate;
    if sample_rate == 0 {
        return Err(DspError::InvalidAudio(
            "WAV sample rate cannot be zero".to_string(),
        ));
    }

    let max_raw_samples = MAX_WAV_SAMPLES.saturating_mul(channels);
    let bytes_per_sample = u64::from(spec.bits_per_sample.max(8).div_ceil(8));
    let max_from_file =
        usize::try_from(file_len / bytes_per_sample).unwrap_or(MAX_PREALLOC_SAMPLES);
    let header_len = usize::try_from(reader.len()).unwrap_or(0);
    let init_cap = header_len.min(max_from_file).min(MAX_PREALLOC_SAMPLES);

    let raw: Vec<f32> = match spec.sample_format {
        SampleFormat::Float => {
            let mut out = Vec::with_capacity(init_cap);
            for s in reader.into_samples::<f32>() {
                if out.len() >= max_raw_samples {
                    return Err(DspError::InvalidAudio(
                        "WAV exceeds maximum supported duration".to_string(),
                    ));
                }
                let v = s?;
                out.push(if v.is_finite() {
                    v.clamp(-1.0, 1.0)
                } else {
                    0.0
                });
            }
            out
        }
        SampleFormat::Int => {
            let max_val = match spec.bits_per_sample {
                1..=31 => ((1_i64 << (spec.bits_per_sample - 1)) as f32).max(1.0),
                _ => i32::MAX as f32,
            };
            let mut out = Vec::with_capacity(init_cap);
            for s in reader.into_samples::<i32>() {
                if out.len() >= max_raw_samples {
                    return Err(DspError::InvalidAudio(
                        "WAV exceeds maximum supported duration".to_string(),
                    ));
                }
                out.push((s? as f32 / max_val).clamp(-1.0, 1.0));
            }
            out
        }
    };

    let samples = if channels == 1 {
        raw
    } else {
        raw.chunks(channels)
            .map(|frame| frame.iter().sum::<f32>() / frame.len() as f32)
            .collect()
    };

    MonoAudio::new(samples, sample_rate)
}

/// Write mono `f32` audio as a 16-bit PCM WAV file (sanitizing non-finite samples and
/// applying private `0o600` permissions on Unix).
pub fn write_wav(path: &Path, audio: &MonoAudio) -> DspResult<()> {
    let spec = WavSpec {
        channels: 1,
        sample_rate: audio.sample_rate,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut writer = WavWriter::create(path, spec)?;
    for &sample in &audio.samples {
        let safe = if sample.is_finite() {
            sample.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let quantized = (safe * f32::from(i16::MAX)).round() as i16;
        writer.write_sample(quantized)?;
    }
    writer.finalize()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn read_wav_sanitizes_non_finite_float_samples() {
        let tmp =
            std::env::temp_dir().join(format!("shadowing_wav_nan_{}.wav", std::process::id()));
        let spec = WavSpec {
            channels: 1,
            sample_rate: 16_000,
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
        };
        let mut writer = WavWriter::create(&tmp, spec).unwrap();
        for s in [0.25_f32, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.5] {
            writer.write_sample(s).unwrap();
        }
        writer.finalize().unwrap();

        let loaded = read_wav(&tmp).unwrap();
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(loaded.samples.len(), 5);
        assert!(loaded.samples.iter().all(|s| s.is_finite()));
        assert_eq!(loaded.samples[1], 0.0);
        assert_eq!(loaded.samples[2], 0.0);
        assert_eq!(loaded.samples[3], 0.0);
    }
}
