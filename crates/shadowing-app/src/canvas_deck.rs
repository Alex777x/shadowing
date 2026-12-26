use std::collections::VecDeque;

use iced::mouse;
use iced::widget::canvas::{self, Action, Event, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};
use shadowing_dsp::{ComparisonReport, PitchContour, WaveformBin, WordProsody};

use crate::app::Message;
use crate::style::{
    ACCENT, BG_DEEP, BG_RAISED, BG_SURFACE, FONT_MONO, HAIRLINE, NATIVE_VOICE, RADIUS_CARD,
    RADIUS_CONTROL, SEMANTIC_DANGER, SEMANTIC_OK, SEMANTIC_WARN, TEXT_MUTED, TEXT_PRIMARY,
    TEXT_SECONDARY,
};

/// Which visual layers are rendered inside the bottom acoustic comparison deck.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeckViewMode {
    #[default]
    All,
    Rhythm,
    Melody,
}

/// Overlay drawn inside the acoustic deck while waiting to begin recording.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DeckRecordingOverlay {
    /// Rhythmic visual count-in (`3 → 2 → 1 → speak`) with progress `0.0..=1.0`.
    CountIn { number: u8, progress: f32 },
    /// Microphone is armed and waiting for the user's voice to launch the pacing guide.
    WaitingForVoice,
}

/// Data rendered by the dual-layer acoustic comparison deck.
#[derive(Debug, Clone, Default)]
pub struct DeckData {
    /// Native phrase waveform bins (used when no comparison take is selected).
    pub native_waveform: Vec<WaveformBin>,
    /// Native phrase normalized pitch contour (used when no comparison take is selected).
    pub native_pitch: Option<PitchContour>,
    /// Optional user take comparison report.
    pub comparison: Option<ComparisonReport>,
    /// Offline acoustic prosody annotations aligned with active word tokens.
    pub word_prosody: Vec<WordProsody>,
    /// Normalized `(x_ratio, word_label, is_stressed)` markers drawn along the canvas bottom.
    pub word_markers: Vec<(f32, String, bool)>,
    /// Normalized playhead position inside the active phrase (`0.0..=1.0`).
    pub playhead_ratio: Option<f32>,
    /// True when the playhead acts as a live pacing guide during recording.
    pub is_recording_guide: bool,
    /// Optional count-in or voice-armed overlay drawn over the waveform.
    pub recording_overlay: Option<DeckRecordingOverlay>,
}

impl DeckData {
    pub fn has_native_audio(&self) -> bool {
        self.comparison.is_some() || !self.native_waveform.is_empty()
    }
}

/// Interactive Canvas program drawing unified 2-voice waveforms and melody curves.
#[derive(Debug)]
pub struct ComparisonDeckCanvas<'a> {
    pub data: &'a DeckData,
    pub cache: &'a canvas::Cache,
    pub view_mode: DeckViewMode,
    pub native_label: &'a str,
    pub user_label: &'a str,
    pub legend_hint: &'a str,
    pub axis_high: &'a str,
    pub axis_mid: &'a str,
    pub axis_low: &'a str,
    pub seek_hint: &'a str,
    pub count_in_hint: &'a str,
    pub waiting_voice_hint: &'a str,
}

impl canvas::Program<Message> for ComparisonDeckCanvas<'_> {
    type State = ();

    fn update(
        &self,
        _state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        if !self.data.has_native_audio() || self.data.is_recording_guide || bounds.width <= 0.0 {
            return None;
        }
        if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event
            && let Some(pos) = cursor.position_in(bounds)
        {
            let ratio = (pos.x / bounds.width).clamp(0.0, 1.0);
            return Some(Action::publish(Message::SeekInSegment(ratio)).and_capture());
        }
        None
    }

    fn mouse_interaction(
        &self,
        _state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if self.data.has_native_audio() && !self.data.is_recording_guide && cursor.is_over(bounds) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let static_geo = self.cache.draw(renderer, bounds.size(), |frame| {
            let w = bounds.width;
            let h = bounds.height;

            // Deep matte obsidian plot surface.
            frame.fill_rectangle(Point::ORIGIN, Size::new(w, h), BG_DEEP);

            let show_bars = matches!(self.view_mode, DeckViewMode::All | DeckViewMode::Rhythm);
            let show_pitch = matches!(self.view_mode, DeckViewMode::All | DeckViewMode::Melody);

            let top_pad = 28.0_f32;
            let bottom_pad = 24.0_f32;
            let usable_h = (h - top_pad - bottom_pad).max(16.0);
            let mid_y = top_pad + usable_h * 0.5;

            // Hairline reference grid with muted mono labels.
            for (y, label_y, label, alpha) in [
                (top_pad, top_pad + 4.0, self.axis_high, 0.06_f32),
                (mid_y, mid_y - 12.0, self.axis_mid, 0.12),
                (
                    top_pad + usable_h,
                    top_pad + usable_h - 14.0,
                    self.axis_low,
                    0.06,
                ),
            ] {
                let line = Path::line(Point::new(0.0, y), Point::new(w, y));
                frame.stroke(
                    &line,
                    Stroke::default()
                        .with_color(Color::from_rgba8(237, 237, 237, alpha))
                        .with_width(1.0),
                );
                if show_pitch && w > 220.0 {
                    frame.fill_text(Text {
                        content: label.to_string(),
                        position: Point::new(w - 64.0, label_y),
                        color: TEXT_MUTED,
                        size: 10.0.into(),
                        font: FONT_MONO,
                        ..Text::default()
                    });
                }
            }

            // Unified 2-voice waveforms: Native = slate-blue, Your take = warm amber.
            if show_bars {
                let native_alpha = if self.view_mode == DeckViewMode::Rhythm {
                    0.44
                } else {
                    0.22
                };
                let user_alpha = if self.view_mode == DeckViewMode::Rhythm {
                    0.48
                } else {
                    0.26
                };

                let native_bins = self
                    .data
                    .comparison
                    .as_ref()
                    .map_or(&self.data.native_waveform, |c| &c.native_waveform);
                draw_waveform_bars(
                    frame,
                    native_bins,
                    0.0,
                    w,
                    mid_y,
                    usable_h * 0.44,
                    Color {
                        a: native_alpha,
                        ..NATIVE_VOICE
                    },
                );

                if let Some(comp) = &self.data.comparison {
                    let (raw_r0, raw_r1) = comp.native_active_range;
                    let r0 = if raw_r0.is_finite() {
                        raw_r0.clamp(0.0, 0.95)
                    } else {
                        0.0
                    };
                    let r1 = if raw_r1.is_finite() {
                        raw_r1.clamp((r0 + 0.05).min(1.0), 1.0)
                    } else {
                        1.0
                    };
                    let x0 = r0 * w;
                    let span_w = ((r1 - r0) * w).max(16.0);
                    draw_waveform_bars(
                        frame,
                        &comp.user_waveform,
                        x0,
                        span_w,
                        mid_y,
                        usable_h * 0.39,
                        Color {
                            a: user_alpha,
                            ..ACCENT
                        },
                    );
                }
            }

            // Crisp pitch/melody curves matching the exact same 2 voice colors (no glow halo).
            let native_pitch = self
                .data
                .comparison
                .as_ref()
                .map(|c| &c.native_pitch)
                .or(self.data.native_pitch.as_ref());

            if show_pitch {
                let native_stroke = if self.view_mode == DeckViewMode::Melody {
                    2.6
                } else {
                    2.2
                };
                let user_stroke = if self.view_mode == DeckViewMode::Melody {
                    3.0
                } else {
                    2.6
                };
                if let Some(pitch) = native_pitch {
                    draw_pitch_curve(
                        frame,
                        pitch,
                        0.0,
                        w,
                        top_pad,
                        usable_h,
                        NATIVE_VOICE,
                        native_stroke,
                    );
                }
                if let Some(comp) = &self.data.comparison {
                    let (raw_r0, raw_r1) = comp.native_active_range;
                    let r0 = if raw_r0.is_finite() {
                        raw_r0.clamp(0.0, 0.95)
                    } else {
                        0.0
                    };
                    let r1 = if raw_r1.is_finite() {
                        raw_r1.clamp((r0 + 0.05).min(1.0), 1.0)
                    } else {
                        1.0
                    };
                    let x0 = r0 * w;
                    let span_w = ((r1 - r0) * w).max(16.0);
                    draw_pitch_curve(
                        frame,
                        &comp.user_pitch,
                        x0,
                        span_w,
                        top_pad,
                        usable_h,
                        ACCENT,
                        user_stroke,
                    );
                }
            }

            // Subtle stressed-word ticks along bottom axis.
            if !self.data.word_markers.is_empty() && w > 280.0 {
                let mut last_right_x = -100.0_f32;
                for (ratio, word, is_stressed) in &self.data.word_markers {
                    if !is_stressed {
                        continue;
                    }
                    let clean = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'');
                    if clean.is_empty() {
                        continue;
                    }
                    let est_w = (clean.chars().count() as f32) * 6.5 + 16.0;
                    let x = (ratio.clamp(0.0, 1.0) * w).clamp(8.0, (w - est_w).max(8.0));
                    if x < last_right_x {
                        continue;
                    }
                    let tick = Path::line(Point::new(x, h - 22.0), Point::new(x, h - 18.0));
                    frame.stroke(
                        &tick,
                        Stroke::default()
                            .with_color(Color { a: 0.45, ..ACCENT })
                            .with_width(1.0),
                    );
                    frame.fill_text(Text {
                        content: clean.to_string(),
                        position: Point::new(x, h - 16.0),
                        color: Color {
                            a: 0.72,
                            ..TEXT_SECONDARY
                        },
                        size: 10.5.into(),
                        font: FONT_MONO,
                        ..Text::default()
                    });
                    last_right_x = x + est_w;
                }
            }

            // Top legend with monospace Hz readouts.
            let native_hz_text = native_pitch
                .and_then(|p| p.median_hz)
                .map_or_else(String::new, |hz| format!(" ({hz:.0} Hz)"));
            let native_legend = format!("● {}{native_hz_text}", self.native_label);
            frame.fill_text(Text {
                content: native_legend,
                position: Point::new(12.0, 8.0),
                color: NATIVE_VOICE,
                size: 11.5.into(),
                font: FONT_MONO,
                ..Text::default()
            });
            if let Some(comp) = &self.data.comparison {
                let user_hz_text = comp
                    .user_pitch
                    .median_hz
                    .map_or_else(String::new, |hz| format!(" ({hz:.0} Hz)"));
                let user_legend = format!("● {}{user_hz_text}", self.user_label);
                frame.fill_text(Text {
                    content: user_legend,
                    position: Point::new(192.0, 8.0),
                    color: ACCENT,
                    size: 11.5.into(),
                    font: FONT_MONO,
                    ..Text::default()
                });
            }
            if w > 680.0 {
                let hint_x = (w - 310.0).max(360.0);
                frame.fill_text(Text {
                    content: self.legend_hint.to_string(),
                    position: Point::new(hint_x, 8.0),
                    color: TEXT_MUTED,
                    size: 11.0.into(),
                    font: FONT_MONO,
                    ..Text::default()
                });
            }

            // Click-to-seek hint when no stressed-word markers occupy the bottom strip.
            if self.data.has_native_audio() && self.data.word_markers.is_empty() && w > 420.0 {
                frame.fill_text(Text {
                    content: self.seek_hint.to_string(),
                    position: Point::new(w - 280.0, h - 16.0),
                    color: TEXT_MUTED,
                    size: 10.5.into(),
                    font: FONT_MONO,
                    ..Text::default()
                });
            }
        });

        // Dynamic overlay layer: crisp playhead cursor, count-in card, or voice-armed pill.
        let mut frame = Frame::new(renderer, bounds.size());
        let w = bounds.width;
        let h = bounds.height;

        if let Some(overlay) = self.data.recording_overlay {
            let start_line = Path::line(Point::new(2.0, 0.0), Point::new(2.0, h));
            frame.stroke(
                &start_line,
                Stroke::default().with_color(ACCENT).with_width(2.0),
            );

            match overlay {
                DeckRecordingOverlay::CountIn { number, progress } => {
                    let pill_w = 272.0_f32.min((w - 24.0).max(160.0));
                    let pill_h = 84.0_f32.min((h - 20.0).max(60.0));
                    let px = (w - pill_w) * 0.5;
                    let py = (h - pill_h) * 0.5;
                    let card = Path::rounded_rectangle(
                        Point::new(px, py),
                        Size::new(pill_w, pill_h),
                        RADIUS_CARD.into(),
                    );
                    frame.fill(
                        &card,
                        Color {
                            a: 0.94,
                            ..BG_SURFACE
                        },
                    );
                    frame.stroke(
                        &card,
                        Stroke::default()
                            .with_color(Color { a: 0.65, ..ACCENT })
                            .with_width(1.0),
                    );
                    frame.fill_text(Text {
                        content: number.to_string(),
                        position: Point::new(px + 24.0, py + (pill_h - 40.0) * 0.5),
                        color: ACCENT,
                        size: 32.0.into(),
                        font: FONT_MONO,
                        ..Text::default()
                    });
                    frame.fill_text(Text {
                        content: self.count_in_hint.to_string(),
                        position: Point::new(px + 64.0, py + pill_h * 0.5 - 10.0),
                        color: TEXT_PRIMARY,
                        size: 12.0.into(),
                        ..Text::default()
                    });
                    let bar_x = px + 16.0;
                    let bar_w = (pill_w - 32.0).max(40.0);
                    let bar_y = py + pill_h - 16.0;
                    let track = Path::rounded_rectangle(
                        Point::new(bar_x, bar_y),
                        Size::new(bar_w, 4.0),
                        2.0.into(),
                    );
                    frame.fill(&track, BG_RAISED);
                    let fill_w = (bar_w * progress.clamp(0.0, 1.0)).max(0.0);
                    if fill_w > 0.5 {
                        let fill = Path::rounded_rectangle(
                            Point::new(bar_x, bar_y),
                            Size::new(fill_w, 4.0),
                            2.0.into(),
                        );
                        frame.fill(&fill, ACCENT);
                    }
                }
                DeckRecordingOverlay::WaitingForVoice => {
                    let pill_w = 292.0_f32.min((w - 24.0).max(180.0));
                    let pill_h = 44.0_f32;
                    let px = (w - pill_w) * 0.5;
                    let py = (h - pill_h) * 0.5;
                    let card = Path::rounded_rectangle(
                        Point::new(px, py),
                        Size::new(pill_w, pill_h),
                        RADIUS_CARD.into(),
                    );
                    frame.fill(
                        &card,
                        Color {
                            a: 0.94,
                            ..BG_SURFACE
                        },
                    );
                    frame.stroke(
                        &card,
                        Stroke::default()
                            .with_color(Color { a: 0.65, ..ACCENT })
                            .with_width(1.0),
                    );
                    frame.fill_text(Text {
                        content: format!("●  {}", self.waiting_voice_hint),
                        position: Point::new(px + 16.0, py + 13.0),
                        color: TEXT_PRIMARY,
                        size: 13.0.into(),
                        ..Text::default()
                    });
                }
            }
        } else if let Some(ratio) = self.data.playhead_ratio {
            let x = (ratio.clamp(0.0, 1.0) * w).clamp(2.0, (w - 2.0).max(2.0));
            let cursor_line = Path::line(Point::new(x, 0.0), Point::new(x, h));
            if self.data.is_recording_guide {
                frame.stroke(
                    &cursor_line,
                    Stroke::default()
                        .with_color(SEMANTIC_DANGER)
                        .with_width(2.0),
                );
                let label_x = (x + 6.0).min((w - 36.0).max(4.0));
                frame.fill_text(Text {
                    content: "Rec".to_string(),
                    position: Point::new(label_x, 8.0),
                    color: SEMANTIC_DANGER,
                    size: 10.5.into(),
                    font: FONT_MONO,
                    ..Text::default()
                });
            } else {
                frame.stroke(
                    &cursor_line,
                    Stroke::default()
                        .with_color(Color {
                            a: 0.85,
                            ..TEXT_PRIMARY
                        })
                        .with_width(1.5),
                );
            }
        }

        vec![static_geo, frame.into_geometry()]
    }
}

fn draw_waveform_bars(
    frame: &mut Frame,
    bins: &[WaveformBin],
    x_offset: f32,
    width: f32,
    mid_y: f32,
    half_height: f32,
    color: Color,
) {
    if bins.is_empty() || width <= 0.0 {
        return;
    }

    let track_peak = bins
        .iter()
        .map(|b| b.max.abs().max(b.min.abs()))
        .fold(0.0_f32, f32::max);
    let norm_scale = if track_peak >= 0.02 {
        1.0 / track_peak
    } else {
        1.0
    };

    let bar_w = (width / bins.len() as f32).max(1.5);
    for (i, bin) in bins.iter().enumerate() {
        let x = x_offset + (i as f32 / bins.len() as f32) * width;
        let amp = (bin.max.abs().max(bin.min.abs()) * norm_scale).clamp(0.0, 1.0);
        let h = (amp * half_height * 2.0).max(2.0);
        frame.fill_rectangle(
            Point::new(x, mid_y - h * 0.5),
            Size::new(bar_w * 0.82, h),
            color,
        );
    }
}

/// Bridge short unvoiced consonant gaps (<= 140 ms) and apply a 5-point triangular smoothing
/// filter so pitch contours read as clean, flowing melody lines rather than choppy fragments.
fn smooth_display_pitch(raw: &[Option<f32>], max_gap_frames: usize) -> Vec<Option<f32>> {
    let mut bridged = raw.to_vec();
    let n = bridged.len();
    let mut i = 0;
    while i < n {
        if bridged[i].is_some() {
            i += 1;
            continue;
        }
        let gap_start = i;
        while i < n && bridged[i].is_none() {
            i += 1;
        }
        let gap_len = i - gap_start;
        if gap_len <= max_gap_frames
            && gap_start > 0
            && i < n
            && let (Some(a), Some(b)) = (bridged[gap_start - 1], bridged[i])
        {
            for (offset, slot) in bridged[gap_start..i].iter_mut().enumerate() {
                let t = (offset + 1) as f32 / (gap_len + 1) as f32;
                *slot = Some(a + (b - a) * t);
            }
        }
    }

    let mut smoothed = bridged.clone();
    let weights = [0.1_f32, 0.2, 0.4, 0.2, 0.1];
    for idx in 0..n {
        if bridged[idx].is_none() {
            continue;
        }
        let mut sum = 0.0_f32;
        let mut wsum = 0.0_f32;
        for (k, &wt) in weights.iter().enumerate() {
            let offset = k as isize - 2;
            let j = idx as isize + offset;
            if j >= 0
                && (j as usize) < n
                && let Some(val) = bridged[j as usize]
            {
                sum += val * wt;
                wsum += wt;
            }
        }
        if wsum > 0.0 {
            smoothed[idx] = Some(sum / wsum);
        }
    }
    smoothed
}

#[allow(clippy::too_many_arguments)]
fn draw_pitch_curve(
    frame: &mut Frame,
    contour: &PitchContour,
    x_offset: f32,
    width: f32,
    pad_y: f32,
    usable_h: f32,
    color: Color,
    stroke_width: f32,
) {
    let n = contour.semitones.len();
    if n < 2 || width <= 0.0 || usable_h <= 0.0 {
        return;
    }

    let max_gap_frames = ((140.0 / contour.frame_ms.max(1.0)).round() as usize).clamp(4, 20);
    let display = smooth_display_pitch(&contour.semitones, max_gap_frames);

    let map_point = |idx: usize, st: f32| -> Point {
        let x = x_offset + (idx as f32 / (n - 1) as f32) * width;
        let norm = ((st.clamp(-8.0, 8.0) + 8.0) / 16.0).clamp(0.0, 1.0);
        let y = pad_y + (1.0 - norm) * usable_h;
        Point::new(x, y)
    };

    let mut run: Vec<Point> = Vec::new();
    for (i, opt_st) in display.iter().enumerate() {
        if let Some(st) = opt_st {
            run.push(map_point(i, *st));
        } else if run.len() >= 2 {
            stroke_polyline(frame, &run, color, stroke_width);
            run.clear();
        } else {
            run.clear();
        }
    }
    if run.len() >= 2 {
        stroke_polyline(frame, &run, color, stroke_width);
    }
}

fn stroke_polyline(frame: &mut Frame, points: &[Point], color: Color, width: f32) {
    let path = Path::new(|builder| {
        if let Some((first, rest)) = points.split_first() {
            builder.move_to(*first);
            for pt in rest {
                builder.line_to(*pt);
            }
        }
    });
    frame.stroke(&path, Stroke::default().with_color(color).with_width(width));
}

/// Visual state of the live microphone waveform bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicWaveMode {
    Idle,
    CountIn,
    WaitingForVoice,
    Active,
}

/// Compact scrolling live microphone waveform inside a quiet obsidian well.
#[derive(Debug)]
pub struct LiveMicWaveCanvas<'a> {
    pub samples: &'a VecDeque<f32>,
    pub mode: MicWaveMode,
    pub phase: f32,
}

impl canvas::Program<Message> for LiveMicWaveCanvas<'_> {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let w = bounds.width;
        let h = bounds.height;
        let mid_y = h * 0.5;

        let border_color = match self.mode {
            MicWaveMode::Active => Color {
                a: 0.55,
                ..SEMANTIC_DANGER
            },
            MicWaveMode::WaitingForVoice | MicWaveMode::CountIn => Color { a: 0.50, ..ACCENT },
            MicWaveMode::Idle => HAIRLINE,
        };
        let bg = Path::rounded_rectangle(Point::ORIGIN, Size::new(w, h), RADIUS_CONTROL.into());
        frame.fill(&bg, BG_DEEP);
        frame.stroke(
            &bg,
            Stroke::default().with_color(border_color).with_width(1.0),
        );

        let bar_count = self.samples.len().max(1);
        let pad_x = 8.0_f32;
        let inner_w = (w - pad_x * 2.0).max(16.0);
        let step = inner_w / bar_count as f32;
        let bar_w = (step * 0.56).clamp(2.0, 4.0);
        let max_h = (h - 8.0).max(4.0);

        for (i, &raw) in self.samples.iter().enumerate() {
            let amp = if raw.is_finite() {
                raw.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (bar_h, color) = match self.mode {
                MicWaveMode::Idle => {
                    let h_val = (2.0 + amp * max_h).min(max_h);
                    (
                        h_val,
                        Color {
                            a: 0.35,
                            ..TEXT_MUTED
                        },
                    )
                }
                // Calm static amber baseline ticks during count-in (no fake pulsing wave).
                MicWaveMode::CountIn => (3.0, Color { a: 0.45, ..ACCENT }),
                MicWaveMode::WaitingForVoice => {
                    let h_val = (3.0 + amp * max_h).min(max_h);
                    let col = if amp >= 0.14 {
                        SEMANTIC_OK
                    } else {
                        Color { a: 0.55, ..ACCENT }
                    };
                    (h_val, col)
                }
                MicWaveMode::Active => {
                    let h_val = (3.0 + amp * max_h).min(max_h);
                    let col = if amp > 0.85 {
                        SEMANTIC_DANGER
                    } else if amp < 0.08 {
                        SEMANTIC_WARN
                    } else {
                        SEMANTIC_OK
                    };
                    (h_val, col)
                }
            };
            let x = pad_x + i as f32 * step + (step - bar_w) * 0.5;
            let bar = Path::rounded_rectangle(
                Point::new(x, mid_y - bar_h * 0.5),
                Size::new(bar_w, bar_h),
                (bar_w * 0.5).into(),
            );
            frame.fill(&bar, color);
        }

        let _ = self.phase;
        vec![frame.into_geometry()]
    }
}

/// Sleek horizontal 4px mastery bar showing practiced and >=80% mastered phrase ratios.
#[derive(Debug, Clone, Copy)]
pub struct MasteryBarCanvas {
    pub practiced_ratio: f32,
    pub mastered_ratio: f32,
    pub celebrating: bool,
}

impl canvas::Program<Message> for MasteryBarCanvas {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let w = bounds.width;
        let h = bounds.height;
        let radius = (h * 0.5).into();

        let track = Path::rounded_rectangle(Point::ORIGIN, Size::new(w, h), radius);
        frame.fill(&track, BG_RAISED);

        let practiced = if self.practiced_ratio.is_finite() {
            self.practiced_ratio.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if practiced > 0.0 {
            let pw = (w * practiced).max(h);
            let p_path = Path::rounded_rectangle(Point::ORIGIN, Size::new(pw.min(w), h), radius);
            frame.fill(
                &p_path,
                Color {
                    a: 0.55,
                    ..NATIVE_VOICE
                },
            );
        }

        let mastered = if self.mastered_ratio.is_finite() {
            self.mastered_ratio.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if mastered > 0.0 {
            let mw = (w * mastered).max(h);
            let m_path = Path::rounded_rectangle(Point::ORIGIN, Size::new(mw.min(w), h), radius);
            let col = if self.celebrating {
                Color::from_rgb8(110, 231, 183)
            } else {
                SEMANTIC_OK
            };
            frame.fill(&m_path, col);
        }

        vec![frame.into_geometry()]
    }
}
