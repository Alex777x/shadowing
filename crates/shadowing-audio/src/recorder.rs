use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use cpal::SampleFormat;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use shadowing_dsp::{MonoAudio, write_wav};

use crate::clock::{AudioClock, resample_linear};
use crate::error::{AudioError, AudioResult};

const INTERNAL_SAMPLE_RATE: u32 = 48_000;
const MAX_RECORDING_SECONDS: usize = 300;
const RING_CAPACITY: usize = 65_536; // Must remain a power of two.

enum RecorderCmd {
    Start {
        reply: mpsc::Sender<AudioResult<()>>,
    },
    Stop {
        dest_wav: PathBuf,
        reply: mpsc::Sender<AudioResult<MonoAudio>>,
    },
    Cancel,
}

/// Cross-platform microphone recorder capturing mono 48 kHz WAV takes.
pub struct MicRecorder {
    cmd_tx: mpsc::Sender<RecorderCmd>,
}

impl MicRecorder {
    /// Spawn the background microphone recorder thread.
    pub fn new(clock: Arc<AudioClock>) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        if let Err(err) = thread::Builder::new()
            .name("shadowing-mic-recorder".to_string())
            .spawn(move || recorder_worker(clock, cmd_rx))
        {
            tracing::error!("Failed to spawn microphone recorder thread: {err}");
        }
        Self { cmd_tx }
    }

    /// Start capturing audio from the default system microphone.
    pub fn start(&self) -> AudioResult<()> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.cmd_tx
            .send(RecorderCmd::Start { reply: reply_tx })
            .map_err(|_| AudioError::WorkerStopped)?;
        reply_rx.recv().map_err(|_| AudioError::WorkerStopped)?
    }

    /// Stop recording, normalize to 48 kHz mono, and save to `dest_wav`.
    pub fn stop_and_save(&self, dest_wav: &Path) -> AudioResult<MonoAudio> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.cmd_tx
            .send(RecorderCmd::Stop {
                dest_wav: dest_wav.to_path_buf(),
                reply: reply_tx,
            })
            .map_err(|_| AudioError::WorkerStopped)?;
        reply_rx.recv().map_err(|_| AudioError::WorkerStopped)?
    }

    /// Abort any active recording without saving to disk.
    pub fn cancel(&self) {
        let _ = self.cmd_tx.send(RecorderCmd::Cancel);
    }
}

/// Safe lock-free single-producer / single-consumer ring buffer for audio callback samples.
struct SampleRingBuffer {
    slots: Box<[AtomicU32]>,
    mask: usize,
    write_idx: AtomicUsize,
    read_idx: AtomicUsize,
}

impl SampleRingBuffer {
    fn new(capacity_pow2: usize) -> Self {
        debug_assert!(capacity_pow2.is_power_of_two());
        let slots: Vec<AtomicU32> = (0..capacity_pow2).map(|_| AtomicU32::new(0)).collect();
        Self {
            slots: slots.into_boxed_slice(),
            mask: capacity_pow2 - 1,
            write_idx: AtomicUsize::new(0),
            read_idx: AtomicUsize::new(0),
        }
    }

    /// Producer-only push called from the real-time audio thread (zero allocations, zero locks).
    fn push(&self, sample: f32) -> bool {
        let w = self.write_idx.load(Ordering::Relaxed);
        let r = self.read_idx.load(Ordering::Acquire);
        if w.wrapping_sub(r) >= self.slots.len() {
            return false;
        }
        self.slots[w & self.mask].store(sample.to_bits(), Ordering::Relaxed);
        self.write_idx.store(w.wrapping_add(1), Ordering::Release);
        true
    }

    /// Consumer-only drain into `out`, stopping once `max_total` samples have been accumulated.
    fn drain_into(&self, out: &mut Vec<f32>, max_total: usize) {
        let mut r = self.read_idx.load(Ordering::Relaxed);
        let w = self.write_idx.load(Ordering::Acquire);
        while r != w {
            if out.len() < max_total {
                let bits = self.slots[r & self.mask].load(Ordering::Relaxed);
                out.push(f32::from_bits(bits));
            }
            r = r.wrapping_add(1);
        }
        self.read_idx.store(r, Ordering::Release);
    }
}

struct ActiveRecording {
    _stream: cpal::Stream,
    ring: Arc<SampleRingBuffer>,
    sample_rate: u32,
    accumulated: Vec<f32>,
    max_samples: usize,
}

fn recorder_worker(clock: Arc<AudioClock>, cmd_rx: mpsc::Receiver<RecorderCmd>) {
    let mut active: Option<ActiveRecording> = None;

    loop {
        let maybe_cmd = if let Some(rec) = active.as_mut() {
            rec.ring.drain_into(&mut rec.accumulated, rec.max_samples);
            match cmd_rx.recv_timeout(Duration::from_millis(20)) {
                Ok(cmd) => Some(cmd),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match cmd_rx.recv() {
                Ok(cmd) => Some(cmd),
                Err(_) => break,
            }
        };

        let Some(cmd) = maybe_cmd else {
            continue;
        };

        match cmd {
            RecorderCmd::Start { reply } => {
                active = None;
                clock.set_recording(false);
                clock.set_mic_rms(0.0);

                match start_input_stream(&clock) {
                    Ok(rec) => {
                        active = Some(rec);
                        clock.set_recording(true);
                        let _ = reply.send(Ok(()));
                    }
                    Err(err) => {
                        let _ = reply.send(Err(err));
                    }
                }
            }
            RecorderCmd::Stop { dest_wav, reply } => {
                clock.set_recording(false);
                clock.set_mic_rms(0.0);

                let Some(mut rec) = active.take() else {
                    let _ = reply.send(Err(AudioError::NotRecording));
                    continue;
                };

                drop(rec._stream);
                rec.ring.drain_into(&mut rec.accumulated, rec.max_samples);
                let resampled =
                    resample_linear(&rec.accumulated, rec.sample_rate, INTERNAL_SAMPLE_RATE);

                let res = MonoAudio::new(resampled, INTERNAL_SAMPLE_RATE).and_then(|audio| {
                    write_wav(&dest_wav, &audio)?;
                    Ok(audio)
                });
                let _ = reply.send(res.map_err(AudioError::from));
            }
            RecorderCmd::Cancel => {
                active = None;
                clock.set_recording(false);
                clock.set_mic_rms(0.0);
            }
        }
    }
}

fn start_input_stream(clock: &Arc<AudioClock>) -> AudioResult<ActiveRecording> {
    let host = cpal::default_host();
    let device = host
        .default_input_device()
        .ok_or(AudioError::NoInputDevice)?;
    let supported_cfg = device
        .default_input_config()
        .map_err(|e| AudioError::Device(e.to_string()))?;

    let sample_format = supported_cfg.sample_format();
    let config: cpal::StreamConfig = supported_cfg.into();
    let sample_rate = config.sample_rate;
    let channels = usize::from(config.channels.max(1));

    let ring = Arc::new(SampleRingBuffer::new(RING_CAPACITY));
    let cb_ring = Arc::clone(&ring);
    let cb_clock = Arc::clone(clock);
    let err_clock = Arc::clone(clock);

    let err_fn = move |err| {
        tracing::error!("Microphone input stream error: {err}");
        err_clock.set_recording(false);
    };

    let stream = match sample_format {
        SampleFormat::F32 => device
            .build_input_stream(
                config,
                move |data: &[f32], _| {
                    push_input_frames(&cb_ring, &cb_clock, channels, data, |s| *s);
                },
                err_fn,
                None,
            )
            .map_err(|e| AudioError::Stream(e.to_string()))?,
        SampleFormat::I16 => device
            .build_input_stream(
                config,
                move |data: &[i16], _| {
                    push_input_frames(&cb_ring, &cb_clock, channels, data, |&s| {
                        (f32::from(s) / f32::from(i16::MAX)).clamp(-1.0, 1.0)
                    });
                },
                err_fn,
                None,
            )
            .map_err(|e| AudioError::Stream(e.to_string()))?,
        SampleFormat::U16 => device
            .build_input_stream(
                config,
                move |data: &[u16], _| {
                    push_input_frames(&cb_ring, &cb_clock, channels, data, |&s| {
                        ((f32::from(s) / f32::from(u16::MAX)) * 2.0 - 1.0).clamp(-1.0, 1.0)
                    });
                },
                err_fn,
                None,
            )
            .map_err(|e| AudioError::Stream(e.to_string()))?,
        other => {
            return Err(AudioError::Stream(format!(
                "unsupported input sample format: {other:?}"
            )));
        }
    };

    stream
        .play()
        .map_err(|e| AudioError::Stream(e.to_string()))?;

    let max_samples = (sample_rate as usize).saturating_mul(MAX_RECORDING_SECONDS);
    Ok(ActiveRecording {
        _stream: stream,
        ring,
        sample_rate,
        accumulated: Vec::with_capacity((sample_rate as usize).saturating_mul(8)),
        max_samples,
    })
}

fn push_input_frames<T>(
    ring: &SampleRingBuffer,
    clock: &AudioClock,
    channels: usize,
    input: &[T],
    to_f32: impl Fn(&T) -> f32,
) {
    if input.is_empty() {
        return;
    }

    let mut sq_sum = 0.0_f32;
    let mut frame_count = 0_usize;
    for frame in input.chunks(channels) {
        let sum: f32 = frame
            .iter()
            .map(|sample| {
                let v = to_f32(sample);
                if v.is_finite() { v } else { 0.0 }
            })
            .sum();
        let mono = (sum / frame.len() as f32).clamp(-1.0, 1.0);
        sq_sum += mono * mono;
        frame_count += 1;
        let _ = ring.push(mono);
    }

    let rms = (sq_sum / frame_count.max(1) as f32).sqrt();
    clock.set_mic_rms(rms);
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn sample_ring_buffer_handles_wraparound_and_max_cap() {
        let ring = SampleRingBuffer::new(16);
        let mut out = Vec::new();

        // Write and drain across multiple wraparound cycles (>16 items).
        for batch in 0..10 {
            for i in 0..12 {
                assert!(ring.push((batch * 12 + i) as f32));
            }
            ring.drain_into(&mut out, 200);
        }
        assert_eq!(out.len(), 120);
        assert_eq!(out[0], 0.0);
        assert_eq!(out[119], 119.0);

        // Verify max_total cap prevents unbounded accumulation.
        for i in 0..10 {
            assert!(ring.push(i as f32));
        }
        ring.drain_into(&mut out, 125);
        assert_eq!(out.len(), 125);
    }
}
