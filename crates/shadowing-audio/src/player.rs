use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;

use cpal::SampleFormat;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use shadowing_dsp::{MonoAudio, normalize_peak, trim_speech_audio, wsola_stretch};

use crate::clock::{AudioClock, resample_linear, source_ms_for_playback_index};
use crate::error::{AudioError, AudioResult};

#[derive(Debug, Clone)]
struct PlaybackClip {
    samples: Vec<f32>,
    sample_rate: u32,
    source_start_ms: u64,
    speed_rate: f32,
    loop_enabled: bool,
    pre_roll_ms: u64,
    inter_loop_pause_ms: u64,
    /// Number of samples at the start of `samples` that track source clock timestamps.
    clock_tracked_len: usize,
    /// Optional `[start_sample, end_sample]` range containing the user's trimmed take.
    take_range: Option<(usize, usize)>,
}

fn apply_edge_fades(samples: &mut [f32], sample_rate: u32, fade_ms: u64) {
    if samples.len() < 2 || sample_rate == 0 || fade_ms == 0 {
        return;
    }
    let fade_len = (((u64::from(sample_rate) * fade_ms) / 1000) as usize).min(samples.len() / 2);
    if fade_len == 0 {
        return;
    }
    let denom = fade_len.max(1) as f32;
    let total = samples.len();
    for i in 0..fade_len {
        let gain = i as f32 / denom;
        samples[i] *= gain;
        samples[total - 1 - i] *= gain;
    }
}

enum PlayerCmd {
    PlayClip {
        clip: PlaybackClip,
        reply: mpsc::Sender<AudioResult<()>>,
    },
    Pause,
    Resume,
    Stop,
    SetLoop(bool),
}

/// Cross-platform audio player driving [`AudioClock`] from the output stream sample counter.
pub struct AudioPlayer {
    cmd_tx: mpsc::Sender<PlayerCmd>,
}

impl AudioPlayer {
    /// Spawn the background audio playback thread (does not open a stream until playback begins).
    pub fn new(clock: Arc<AudioClock>) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        if let Err(err) = thread::Builder::new()
            .name("shadowing-audio-player".to_string())
            .spawn(move || player_worker(clock, cmd_rx))
        {
            tracing::error!("Failed to spawn audio player thread: {err}");
        }
        Self { cmd_tx }
    }

    /// Play a native audio slice with pitch-preserving speed scaling, optional pre-roll, and looping.
    pub fn play_native(
        &self,
        native_slice: &MonoAudio,
        source_start_ms: u64,
        speed_rate: f32,
        loop_enabled: bool,
        pre_roll_ms: u64,
    ) -> AudioResult<()> {
        let mut stretched = wsola_stretch(native_slice, speed_rate)?;
        apply_edge_fades(&mut stretched.samples, stretched.sample_rate, 15);
        let len = stretched.samples.len();
        let inter_loop_pause_ms = if loop_enabled {
            if pre_roll_ms > 0 { 120 } else { 280 }
        } else {
            0
        };
        self.send_clip(PlaybackClip {
            samples: stretched.samples,
            sample_rate: stretched.sample_rate,
            source_start_ms,
            speed_rate,
            loop_enabled,
            pre_roll_ms,
            inter_loop_pause_ms,
            clock_tracked_len: len,
            take_range: None,
        })
    }

    /// Play a user's trimmed recorded take with peak normalization so quiet mic takes are audible.
    pub fn play_take(&self, take: &MonoAudio, source_start_ms: u64) -> AudioResult<()> {
        let trimmed = trim_speech_audio(take);
        let mut normalized = normalize_peak(&trimmed.samples, 0.65, 8.0);
        apply_edge_fades(&mut normalized, trimmed.sample_rate, 15);
        let len = normalized.len();
        self.send_clip(PlaybackClip {
            samples: normalized,
            sample_rate: trimmed.sample_rate,
            source_start_ms,
            speed_rate: 1.0,
            loop_enabled: false,
            pre_roll_ms: 100,
            inter_loop_pause_ms: 0,
            clock_tracked_len: 0,
            take_range: Some((0, len)),
        })
    }

    /// Play the native clip followed by a 250 ms pause and then the trimmed, normalized user's take.
    pub fn play_ab_compare(
        &self,
        native_slice: &MonoAudio,
        source_start_ms: u64,
        speed_rate: f32,
        user_take: &MonoAudio,
    ) -> AudioResult<()> {
        let mut native_stretched = wsola_stretch(native_slice, speed_rate)?;
        let sr = native_stretched.sample_rate;
        apply_edge_fades(&mut native_stretched.samples, sr, 15);
        let native_len = native_stretched.samples.len();

        let gap_samples = (sr as usize) / 4; // 250 ms
        let user_trimmed = trim_speech_audio(user_take);
        let user_norm = normalize_peak(&user_trimmed.samples, 0.65, 8.0);
        let mut user_resampled = resample_linear(&user_norm, user_trimmed.sample_rate, sr);
        apply_edge_fades(&mut user_resampled, sr, 15);

        let take_start = native_len + gap_samples;
        let mut combined = Vec::with_capacity(take_start + user_resampled.len());
        combined.extend_from_slice(&native_stretched.samples);
        combined.resize(take_start, 0.0);
        combined.extend_from_slice(&user_resampled);
        let total_len = combined.len();

        self.send_clip(PlaybackClip {
            samples: combined,
            sample_rate: sr,
            source_start_ms,
            speed_rate,
            loop_enabled: false,
            pre_roll_ms: 200,
            inter_loop_pause_ms: 0,
            clock_tracked_len: native_len,
            take_range: Some((take_start, total_len)),
        })
    }

    /// Pause current playback without resetting the cursor.
    pub fn pause(&self) {
        let _ = self.cmd_tx.send(PlayerCmd::Pause);
    }

    /// Resume paused playback.
    pub fn resume(&self) {
        let _ = self.cmd_tx.send(PlayerCmd::Resume);
    }

    /// Stop playback and reset state.
    pub fn stop(&self) {
        let _ = self.cmd_tx.send(PlayerCmd::Stop);
    }

    /// Toggle A-B looping dynamically.
    pub fn set_loop(&self, enabled: bool) {
        let _ = self.cmd_tx.send(PlayerCmd::SetLoop(enabled));
    }

    fn send_clip(&self, clip: PlaybackClip) -> AudioResult<()> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.cmd_tx
            .send(PlayerCmd::PlayClip {
                clip,
                reply: reply_tx,
            })
            .map_err(|_| AudioError::WorkerStopped)?;
        reply_rx.recv().map_err(|_| AudioError::WorkerStopped)?
    }
}

const STATE_PLAYING: u8 = 0;
const STATE_PAUSED: u8 = 1;
const STATE_FINISHED: u8 = 2;

struct SharedPlaybackState {
    samples: Vec<f32>,
    sample_rate: u32,
    source_start_ms: u64,
    speed_rate: f32,
    clock_tracked_len: usize,
    take_range: Option<(usize, usize)>,
    pre_roll_samples: usize,
    pause_samples: usize,
    cursor: AtomicUsize,
    lifecycle: AtomicU8,
    loop_enabled: AtomicBool,
}

fn player_worker(clock: Arc<AudioClock>, cmd_rx: mpsc::Receiver<PlayerCmd>) {
    let mut _active_stream: Option<cpal::Stream> = None;
    let mut active_state: Option<Arc<SharedPlaybackState>> = None;

    while let Ok(cmd) = cmd_rx.recv() {
        match cmd {
            PlayerCmd::PlayClip { clip, reply } => {
                // Drop any previous stream before opening the new one.
                _active_stream = None;
                active_state = None;
                clock.set_playing(false);
                clock.set_paused(false);
                clock.set_take_progress(None);

                if clip.samples.is_empty() {
                    let _ = reply.send(Ok(()));
                    continue;
                }

                let res = start_output_stream(&clock, clip);
                match res {
                    Ok((stream, state)) => {
                        _active_stream = Some(stream);
                        active_state = Some(state);
                        let _ = reply.send(Ok(()));
                    }
                    Err(err) => {
                        clock.set_paused(false);
                        clock.set_playing(false);
                        let _ = reply.send(Err(err));
                    }
                }
            }
            PlayerCmd::Pause => {
                if let Some(state) = &active_state
                    && state
                        .lifecycle
                        .compare_exchange(
                            STATE_PLAYING,
                            STATE_PAUSED,
                            Ordering::AcqRel,
                            Ordering::Acquire,
                        )
                        .is_ok()
                {
                    clock.set_paused(true);
                    clock.set_playing(false);
                }
            }
            PlayerCmd::Resume => {
                if let Some(state) = &active_state
                    && state
                        .lifecycle
                        .compare_exchange(
                            STATE_PAUSED,
                            STATE_PLAYING,
                            Ordering::AcqRel,
                            Ordering::Acquire,
                        )
                        .is_ok()
                {
                    clock.set_paused(false);
                    clock.set_playing(true);
                }
            }
            PlayerCmd::Stop => {
                _active_stream = None;
                active_state = None;
                clock.set_paused(false);
                clock.set_playing(false);
                clock.set_take_progress(None);
            }
            PlayerCmd::SetLoop(enabled) => {
                if let Some(state) = &active_state {
                    state.loop_enabled.store(enabled, Ordering::Relaxed);
                }
            }
        }
    }
}

fn start_output_stream(
    clock: &Arc<AudioClock>,
    clip: PlaybackClip,
) -> AudioResult<(cpal::Stream, Arc<SharedPlaybackState>)> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or(AudioError::NoOutputDevice)?;
    let supported_cfg = device
        .default_output_config()
        .map_err(|e| AudioError::Device(e.to_string()))?;

    let sample_format = supported_cfg.sample_format();
    let config: cpal::StreamConfig = supported_cfg.into();
    let dst_rate = config.sample_rate;
    let channels = usize::from(config.channels.max(1));

    let resampled = resample_linear(&clip.samples, clip.sample_rate, dst_rate);
    let scale = if clip.sample_rate > 0 {
        f64::from(dst_rate) / f64::from(clip.sample_rate)
    } else {
        0.0
    };
    let tracked_scaled = ((clip.clock_tracked_len as f64) * scale).round() as usize;
    let take_range_scaled = clip.take_range.map(|(s, e)| {
        (
            ((s as f64) * scale).round() as usize,
            ((e as f64) * scale).round() as usize,
        )
    });
    let pre_roll_samples = ((u64::from(dst_rate) * clip.pre_roll_ms) / 1000) as usize;
    let pause_samples = ((u64::from(dst_rate) * clip.inter_loop_pause_ms) / 1000) as usize;

    clock.set_position_ms(clip.source_start_ms);
    clock.set_take_progress(None);

    let state = Arc::new(SharedPlaybackState {
        samples: resampled,
        sample_rate: dst_rate,
        source_start_ms: clip.source_start_ms,
        speed_rate: clip.speed_rate,
        clock_tracked_len: tracked_scaled,
        take_range: take_range_scaled,
        pre_roll_samples,
        pause_samples,
        cursor: AtomicUsize::new(0),
        lifecycle: AtomicU8::new(STATE_PLAYING),
        loop_enabled: AtomicBool::new(clip.loop_enabled),
    });

    let err_clock = Arc::clone(clock);
    let err_state = Arc::clone(&state);
    let err_fn = move |err| {
        tracing::error!("Audio output stream error: {err}");
        err_state.lifecycle.store(STATE_FINISHED, Ordering::Release);
        err_clock.set_paused(false);
        err_clock.set_playing(false);
        err_clock.set_take_progress(None);
    };

    let cb_state = Arc::clone(&state);
    let cb_clock = Arc::clone(clock);

    let stream = match sample_format {
        SampleFormat::F32 => device
            .build_output_stream(
                config,
                move |data: &mut [f32], _| {
                    fill_output_buffer(&cb_state, &cb_clock, channels, data, |s| s);
                },
                err_fn,
                None,
            )
            .map_err(|e| AudioError::Stream(e.to_string()))?,
        SampleFormat::I16 => device
            .build_output_stream(
                config,
                move |data: &mut [i16], _| {
                    fill_output_buffer(&cb_state, &cb_clock, channels, data, |s| {
                        (s.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16
                    });
                },
                err_fn,
                None,
            )
            .map_err(|e| AudioError::Stream(e.to_string()))?,
        SampleFormat::U16 => device
            .build_output_stream(
                config,
                move |data: &mut [u16], _| {
                    fill_output_buffer(&cb_state, &cb_clock, channels, data, |s| {
                        let norm = (s.clamp(-1.0, 1.0) + 1.0) * 0.5;
                        (norm * f32::from(u16::MAX)).round() as u16
                    });
                },
                err_fn,
                None,
            )
            .map_err(|e| AudioError::Stream(e.to_string()))?,
        other => {
            return Err(AudioError::Stream(format!(
                "unsupported output sample format: {other:?}"
            )));
        }
    };

    // Publish playing state before starting the stream so a fast/short callback can cleanly
    // transition it back to false without being overwritten afterwards.
    clock.set_paused(false);
    clock.set_playing(true);

    if let Err(err) = stream.play() {
        state.lifecycle.store(STATE_FINISHED, Ordering::Release);
        clock.set_playing(false);
        return Err(AudioError::Stream(err.to_string()));
    }

    Ok((stream, state))
}

fn fill_output_buffer<T: Copy>(
    state: &SharedPlaybackState,
    clock: &AudioClock,
    channels: usize,
    output: &mut [T],
    convert: impl Fn(f32) -> T,
) {
    let silence = convert(0.0);
    if state.lifecycle.load(Ordering::Acquire) != STATE_PLAYING {
        output.fill(silence);
        return;
    }

    let len = state.samples.len();
    if len == 0 {
        state.lifecycle.store(STATE_FINISHED, Ordering::Release);
        clock.set_paused(false);
        clock.set_playing(false);
        clock.set_take_progress(None);
        output.fill(silence);
        return;
    }

    let loop_enabled = state.loop_enabled.load(Ordering::Relaxed);
    let mut pos = state.cursor.load(Ordering::Relaxed);
    let total_audio = state.pre_roll_samples + len;
    let total_cycle = total_audio + state.pause_samples.max(usize::from(loop_enabled));
    let mut finished_now = false;

    for frame in output.chunks_mut(channels) {
        if pos < state.pre_roll_samples {
            frame.fill(silence);
            pos += 1;
        } else if pos < total_audio {
            let sample = convert(state.samples[pos - state.pre_roll_samples]);
            frame.fill(sample);
            pos += 1;
        } else if loop_enabled {
            frame.fill(silence);
            pos += 1;
            if pos >= total_cycle {
                pos = 0;
            }
        } else {
            frame.fill(silence);
            finished_now = true;
        }
    }

    state.cursor.store(pos, Ordering::Relaxed);

    if finished_now {
        state.lifecycle.store(STATE_FINISHED, Ordering::Release);
        clock.set_paused(false);
        clock.set_playing(false);
        clock.set_take_progress(None);
    } else if pos < state.pre_roll_samples {
        clock.set_position_ms(state.source_start_ms);
        clock.set_take_progress(None);
    } else {
        let audio_pos = pos - state.pre_roll_samples;
        if state.clock_tracked_len > 0 && audio_pos <= state.clock_tracked_len {
            let ms = source_ms_for_playback_index(
                audio_pos,
                state.sample_rate,
                state.source_start_ms,
                state.speed_rate,
            );
            clock.set_position_ms(ms);
            clock.set_take_progress(None);
        } else if let Some((t_start, t_end)) = state.take_range
            && t_end > t_start
        {
            let p = if audio_pos >= t_start {
                ((audio_pos.min(t_end) - t_start) as f32 / (t_end - t_start) as f32).clamp(0.0, 1.0)
            } else {
                // Brief 250 ms gap between A (native) and B (user take).
                0.0
            };
            clock.set_take_progress(Some(p));
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn edge_fades_ramp_both_ends_smoothly() {
        let mut buf = vec![1.0_f32; 1_000];
        apply_edge_fades(&mut buf, 10_000, 15); // 150 samples each side
        assert!((buf[0]).abs() < 1e-6);
        assert!(buf[75] > 0.45 && buf[75] < 0.55);
        assert!((buf[500] - 1.0).abs() < 1e-6);
        assert!(buf[924] > 0.45 && buf[924] < 0.55);
        assert!((buf[999]).abs() < 1e-6);

        let mut empty: Vec<f32> = Vec::new();
        apply_edge_fades(&mut empty, 48_000, 15);
        assert!(empty.is_empty());

        let mut tiny = vec![0.8_f32; 4];
        apply_edge_fades(&mut tiny, 48_000, 15);
        assert!((tiny[0]).abs() < 1e-6);
        assert!((tiny[3]).abs() < 1e-6);
    }
}
