use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use serde::Deserialize;

/// Single decoded video frame ready for Iced `image::Handle::from_rgba`.
#[derive(Debug, Clone)]
pub struct RgbaFrame {
    /// Timestamp of this frame in media milliseconds.
    pub timestamp_ms: u64,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Shared packed RGBA8 pixel buffer (`width * height * 4` bytes).
    pub rgba: Arc<[u8]>,
}

/// Abstraction over video frame decoding so the UI stays decoupled from FFmpeg internals.
pub trait VideoDecoder: Send {
    /// Fetch the closest decoded frame for `timestamp_ms` if ready.
    fn frame_at(&mut self, timestamp_ms: u64) -> Option<RgbaFrame>;
}

#[derive(Debug)]
struct DecodedWindow {
    start_ms: u64,
    end_ms: u64,
    frames: Vec<RgbaFrame>,
}

#[derive(Debug, Deserialize)]
struct ProbeStreams {
    streams: Option<Vec<ProbeVideoStream>>,
}

#[derive(Debug, Deserialize)]
struct ProbeVideoStream {
    width: Option<u32>,
    height: Option<u32>,
}

const WINDOW_DURATION_MS: u64 = 12_000;
const TARGET_FPS: u64 = 10;
const TARGET_WIDTH: u32 = 480;
const MAX_SCALED_HEIGHT: u32 = 720;
const MAX_WINDOW_BYTES: u64 = 80 * 1024 * 1024;
const DECODE_TIMEOUT: Duration = Duration::from_secs(20);

/// Background windowed video frame decoder backed by `ffmpeg` rawvideo output.
///
/// Uses a 2-slot cache (`[current, prefetched]`) so prefetching the next 12 s window
/// never evicts the currently playing window, and drops evicted buffers outside the lock.
pub struct WindowedVideoDecoder {
    cache: Arc<Mutex<[Option<DecodedWindow>; 2]>>,
    in_flight_window: Arc<Mutex<Option<u64>>>,
    request_tx: mpsc::Sender<u64>,
}

impl WindowedVideoDecoder {
    /// Start a background decoder for `video_path`, probing real video dimensions automatically.
    pub fn open(video_path: PathBuf) -> Option<Self> {
        let canonical = std::fs::canonicalize(&video_path).ok()?;
        if !canonical.is_file() {
            return None;
        }

        let cache: Arc<Mutex<[Option<DecodedWindow>; 2]>> = Arc::new(Mutex::new([None, None]));
        let in_flight_window = Arc::new(Mutex::new(None));
        let (request_tx, request_rx) = mpsc::channel::<u64>();

        let worker_cache = Arc::clone(&cache);
        let worker_flight = Arc::clone(&in_flight_window);

        thread::Builder::new()
            .name("shadowing-video-decoder".to_string())
            .spawn(move || {
                let Some((scaled_w, scaled_h)) = probe_scaled_dimensions(&canonical) else {
                    return;
                };

                while let Ok(mut window_start_ms) = request_rx.recv() {
                    // Drain stale requests so rapid seeking decodes only the latest position.
                    while let Ok(newer) = request_rx.try_recv() {
                        window_start_ms = newer;
                    }
                    let decoded = decode_window(&canonical, window_start_ms, scaled_w, scaled_h)
                        .ok()
                        .map(|frames| DecodedWindow {
                            start_ms: window_start_ms,
                            end_ms: window_start_ms + WINDOW_DURATION_MS,
                            frames,
                        });
                    // Drop the evicted ~60 MB window OUTSIDE the mutex so UI never stalls.
                    let mut evicted: Option<DecodedWindow> = None;
                    if let Some(new_win) = decoded
                        && let Ok(mut guard) = worker_cache.lock()
                    {
                        evicted = guard[1].take();
                        let prev_0 = guard[0].take();
                        guard[0] = Some(new_win);
                        guard[1] = prev_0;
                    }
                    drop(evicted);

                    if let Ok(mut flight) = worker_flight.lock() {
                        *flight = None;
                    }
                }
            })
            .ok()?;

        let mut decoder = Self {
            cache,
            in_flight_window,
            request_tx,
        };
        // Pre-warm the initial window immediately.
        let _ = decoder.request_window(0);
        Some(decoder)
    }

    fn request_window(&mut self, window_start_ms: u64) -> bool {
        if let Ok(mut flight) = self.in_flight_window.lock() {
            if *flight == Some(window_start_ms) {
                return false;
            }
            *flight = Some(window_start_ms);
        }
        self.request_tx.send(window_start_ms).is_ok()
    }
}

impl VideoDecoder for WindowedVideoDecoder {
    fn frame_at(&mut self, timestamp_ms: u64) -> Option<RgbaFrame> {
        let target_window = (timestamp_ms / WINDOW_DURATION_MS) * WINDOW_DURATION_MS;

        let (matched_frame, prefetch_window) = {
            let guard = self.cache.lock().ok()?;
            let has_window = |start_ms: u64| guard.iter().flatten().any(|w| w.start_ms == start_ms);
            let current = guard
                .iter()
                .flatten()
                .find(|w| timestamp_ms >= w.start_ms && timestamp_ms < w.end_ms);

            match current {
                Some(window) => {
                    let frame = pick_closest_frame(&window.frames, timestamp_ms);
                    let next = (window.end_ms.saturating_sub(timestamp_ms) < 2_500
                        && !has_window(window.end_ms))
                    .then_some(window.end_ms);
                    (frame, next)
                }
                None => (None, Some(target_window)),
            }
        };

        if let Some(next_win) = prefetch_window {
            let _ = self.request_window(next_win);
        }

        matched_frame
    }
}

fn probe_scaled_dimensions(canonical_path: &Path) -> Option<(u32, u32)> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "quiet",
            "-protocol_whitelist",
            "file",
            "-select_streams",
            "v:0",
            "-print_format",
            "json",
            "-show_streams",
            "-i",
        ])
        .arg(canonical_path)
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let parsed: ProbeStreams = serde_json::from_slice(&output.stdout).ok()?;
    let stream = parsed
        .streams?
        .into_iter()
        .find(|s| s.width.unwrap_or(0) > 0 && s.height.unwrap_or(0) > 0)?;

    let orig_w = stream.width?;
    let orig_h = stream.height?;
    let mut scaled_w = orig_w.clamp(2, TARGET_WIDTH) & !1;
    let mut scaled_h = (((u64::from(orig_h) * u64::from(scaled_w)) / u64::from(orig_w))
        .clamp(2, u64::from(MAX_SCALED_HEIGHT)) as u32)
        & !1;
    if u64::from(orig_h) * u64::from(scaled_w) > u64::from(orig_w) * u64::from(MAX_SCALED_HEIGHT) {
        scaled_h = MAX_SCALED_HEIGHT;
        scaled_w = (((u64::from(orig_w) * u64::from(scaled_h)) / u64::from(orig_h))
            .clamp(2, u64::from(TARGET_WIDTH)) as u32)
            & !1;
    }
    Some((scaled_w.max(2), scaled_h.max(2)))
}

fn pick_closest_frame(frames: &[RgbaFrame], timestamp_ms: u64) -> Option<RgbaFrame> {
    if frames.is_empty() {
        return None;
    }
    let idx = frames.partition_point(|f| f.timestamp_ms <= timestamp_ms);
    if idx == 0 {
        return frames.first().cloned();
    }
    if idx >= frames.len() {
        return frames.last().cloned();
    }
    let prev = &frames[idx - 1];
    let next = &frames[idx];
    if timestamp_ms.abs_diff(prev.timestamp_ms) <= timestamp_ms.abs_diff(next.timestamp_ms) {
        Some(prev.clone())
    } else {
        Some(next.clone())
    }
}

fn decode_window(
    canonical_path: &Path,
    start_ms: u64,
    width: u32,
    height: u32,
) -> Result<Vec<RgbaFrame>, std::io::Error> {
    let frame_bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .unwrap_or(0);
    if frame_bytes == 0 {
        return Ok(Vec::new());
    }

    let ss = format!("{:.3}", start_ms as f64 / 1000.0);
    let dur = format!("{:.3}", WINDOW_DURATION_MS as f64 / 1000.0);
    let vf = format!("scale={width}:{height},fps={TARGET_FPS}");

    let mut child = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-ss",
            &ss,
            "-t",
            &dur,
            "-i",
        ])
        .arg(canonical_path)
        .args(["-an", "-vf", &vf, "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;

    let started = Instant::now();
    let mut raw = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        let mut reader = stdout.take(MAX_WINDOW_BYTES);
        let mut chunk = [0_u8; 64 * 1024];
        loop {
            if started.elapsed() > DECODE_TIMEOUT {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(Vec::new());
            }
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => raw.extend_from_slice(&chunk[..n]),
                Err(_) => break,
            }
        }
    }
    let status = child.wait()?;
    if !status.success() {
        return Ok(Vec::new());
    }

    let step_ms = 1000 / TARGET_FPS;
    let frames = raw
        .chunks_exact(frame_bytes)
        .enumerate()
        .map(|(i, chunk)| RgbaFrame {
            timestamp_ms: start_ms + (i as u64) * step_ms,
            width,
            height,
            rgba: Arc::from(chunk),
        })
        .collect();

    Ok(frames)
}
