use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry};
use iced::widget::{button, container, row, text};
use iced::{Alignment, Border, Color, Element, Length, Point, Rectangle, Renderer, Size, Theme};
use shadowing_core::UiLanguage;

use crate::app::{Message, Tab};

pub fn format_ms(ms: u64) -> String {
    let total_secs = ms / 1000;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    let tenths = (ms % 1000) / 100;
    format!("{mins:02}:{secs:02}.{tenths}")
}

pub fn format_duration_short(ms: u64) -> String {
    format!("{:.1}s", ms as f64 / 1000.0)
}

/// Format a media duration unambiguously (e.g. `10 мин 45 сек` / `10m 45s`, `1 ч 5 мин 12 сек`).
pub fn format_human_duration(ms: u64, lang: UiLanguage) -> String {
    let total_secs = ms / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;

    match lang {
        UiLanguage::Ru => {
            if hours > 0 {
                format!("{hours} ч {mins} мин {secs} сек")
            } else if mins > 0 {
                format!("{mins} мин {secs} сек")
            } else {
                format!("{secs} сек")
            }
        }
        UiLanguage::En | UiLanguage::Es => {
            if hours > 0 {
                format!("{hours}h {mins}m {secs}s")
            } else if mins > 0 {
                format!("{mins}m {secs}s")
            } else {
                format!("{secs}s")
            }
        }
    }
}

pub fn score_color(score: f32) -> Color {
    if score >= 80.0 {
        Color::from_rgb8(16, 185, 129) // emerald
    } else if score >= 60.0 {
        Color::from_rgb8(245, 158, 11) // amber
    } else {
        Color::from_rgb8(248, 113, 113) // coral-red
    }
}

pub fn pace_color(pace: f32) -> Color {
    if (0.85..=1.18).contains(&pace) {
        Color::from_rgb8(16, 185, 129)
    } else if (0.70..=1.35).contains(&pace) {
        Color::from_rgb8(245, 158, 11)
    } else {
        Color::from_rgb8(248, 113, 113)
    }
}

fn brighten(c: Color, delta: f32) -> Color {
    Color {
        r: (c.r + delta).clamp(0.0, 1.0),
        g: (c.g + delta).clamp(0.0, 1.0),
        b: (c.b + delta).clamp(0.0, 1.0),
        a: c.a,
    }
}

pub fn tab_button(label: &str, target: Tab, current: Tab) -> Element<'_, Message> {
    let active = target == current;
    selectable_btn(label.to_string(), active, Message::SwitchTab(target))
}

pub fn selectable_btn(label: String, active: bool, msg: Message) -> Element<'static, Message> {
    let base = if active {
        Color::from_rgb8(14, 116, 144)
    } else {
        Color::from_rgb8(38, 45, 61)
    };
    let border_col = if active {
        Color::from_rgb8(56, 189, 248)
    } else {
        Color::from_rgb8(58, 69, 92)
    };
    button(text(label).size(13))
        .on_press(msg)
        .padding([6, 12])
        .style(move |_theme, status| {
            let bg = match status {
                button::Status::Active => base,
                button::Status::Hovered => brighten(base, 0.08),
                button::Status::Pressed => brighten(base, -0.06),
                button::Status::Disabled => Color { a: 0.45, ..base },
            };
            let text_color = match status {
                button::Status::Disabled => Color::from_rgba8(203, 213, 225, 0.55),
                _ => Color::WHITE,
            };
            button::Style {
                background: Some(bg.into()),
                text_color,
                border: Border {
                    radius: 6.0.into(),
                    width: if active { 1.0 } else { 0.5 },
                    color: border_col,
                },
                ..button::Style::default()
            }
        })
        .into()
}

pub fn primary_btn_style(_theme: &Theme, status: button::Status) -> button::Style {
    let base = Color::from_rgb8(14, 116, 144);
    let bg = match status {
        button::Status::Active => base,
        button::Status::Hovered => brighten(base, 0.09),
        button::Status::Pressed => brighten(base, -0.06),
        button::Status::Disabled => Color::from_rgba8(14, 116, 144, 0.40),
    };
    button::Style {
        background: Some(bg.into()),
        text_color: Color::WHITE,
        border: Border {
            radius: 6.0.into(),
            width: 1.0,
            color: Color::from_rgb8(56, 189, 248),
        },
        ..button::Style::default()
    }
}

pub fn danger_btn_style(_theme: &Theme, status: button::Status) -> button::Style {
    let base = Color::from_rgb8(185, 28, 28);
    let bg = match status {
        button::Status::Active => base,
        button::Status::Hovered => brighten(base, 0.10),
        button::Status::Pressed => brighten(base, -0.07),
        button::Status::Disabled => Color::from_rgba8(185, 28, 28, 0.40),
    };
    button::Style {
        background: Some(bg.into()),
        text_color: Color::WHITE,
        border: Border {
            radius: 6.0.into(),
            width: 1.0,
            color: Color::from_rgb8(248, 113, 113),
        },
        ..button::Style::default()
    }
}

pub fn ghost_btn_style(_theme: &Theme, status: button::Status) -> button::Style {
    let base = Color::from_rgb8(34, 41, 56);
    let bg = match status {
        button::Status::Active => base,
        button::Status::Hovered => brighten(base, 0.09),
        button::Status::Pressed => brighten(base, -0.05),
        button::Status::Disabled => Color::from_rgba8(34, 41, 56, 0.40),
    };
    button::Style {
        background: Some(bg.into()),
        text_color: Color::from_rgb8(226, 232, 240),
        border: Border {
            radius: 6.0.into(),
            width: 0.75,
            color: Color::from_rgb8(55, 65, 85),
        },
        ..button::Style::default()
    }
}

pub fn segment_row_style(is_active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    let base = if is_active {
        Color::from_rgb8(30, 44, 68)
    } else {
        Color::from_rgb8(21, 26, 36)
    };
    let border_col = if is_active {
        Color::from_rgb8(56, 189, 248)
    } else {
        Color::from_rgb8(36, 44, 60)
    };
    move |_theme, status| {
        let bg = match status {
            button::Status::Active => base,
            button::Status::Hovered => brighten(base, 0.05),
            button::Status::Pressed => brighten(base, -0.04),
            button::Status::Disabled => Color { a: 0.5, ..base },
        };
        button::Style {
            background: Some(bg.into()),
            text_color: Color::WHITE,
            border: Border {
                radius: 6.0.into(),
                width: if is_active { 1.5 } else { 0.75 },
                color: border_col,
            },
            ..button::Style::default()
        }
    }
}

pub fn colored_score_badge<'a>(
    label: &'a str,
    value: String,
    accent: Color,
    active: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let base_bg = Color {
        a: if active { 0.28 } else { 0.16 },
        ..accent
    };
    let border_col = Color {
        a: if active { 0.95 } else { 0.55 },
        ..accent
    };
    button(
        row![
            text(label).size(12).color(Color::from_rgb8(203, 213, 225)),
            text(value).size(14).color(accent),
            text("?").size(11).color(Color { a: 0.75, ..accent }),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .on_press(on_press)
    .padding([5, 11])
    .style(move |_theme, status| {
        let bg = match status {
            button::Status::Hovered => Color {
                a: (base_bg.a + 0.12).min(0.45),
                ..accent
            },
            button::Status::Pressed => Color {
                a: (base_bg.a + 0.18).min(0.55),
                ..accent
            },
            _ => base_bg,
        };
        button::Style {
            background: Some(bg.into()),
            text_color: accent,
            border: Border {
                radius: 12.0.into(),
                width: if active { 1.5 } else { 1.0 },
                color: border_col,
            },
            ..button::Style::default()
        }
    })
    .into()
}

pub fn panel_style(bg: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(bg.into()),
        border: Border {
            radius: 8.0.into(),
            width: 1.0,
            color: Color::from_rgb8(45, 55, 72),
        },
        ..container::Style::default()
    }
}

pub fn pill_style(bg: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(bg.into()),
        border: Border {
            radius: 12.0.into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

#[derive(Debug, Clone, Copy)]
struct PulseBarCanvas {
    phase: f32,
    accent: Color,
}

impl canvas::Program<Message> for PulseBarCanvas {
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

        // Track background.
        frame.fill_rectangle(
            Point::ORIGIN,
            Size::new(w, h),
            Color::from_rgba8(51, 65, 85, 0.55),
        );

        // Smooth oscillating glowing indicator pill.
        let seg_w = (w * 0.28).clamp(36.0, w.max(36.0));
        let travel = (w - seg_w).max(0.0);
        let t = (self.phase * std::f32::consts::TAU).sin() * 0.5 + 0.5;
        let x = travel * t;

        // Soft outer glow.
        frame.fill_rectangle(
            Point::new((x - 8.0).max(0.0), 0.0),
            Size::new((seg_w + 16.0).min(w), h),
            Color {
                a: 0.32,
                ..self.accent
            },
        );
        // Core bar.
        frame.fill_rectangle(Point::new(x, 0.0), Size::new(seg_w, h), self.accent);

        vec![frame.into_geometry()]
    }
}

/// Sleek animated indeterminate progress bar for async media loading and DSP analysis.
pub fn loading_bar(phase: f32, accent: Color) -> Element<'static, Message> {
    iced::widget::canvas(PulseBarCanvas { phase, accent })
        .width(Length::Fill)
        .height(Length::Fixed(5.0))
        .into()
}

/// Estimate actual spoken words-per-minute for a phrase scaled by `speed_rate`.
pub fn estimate_phrase_wpm(word_count: usize, duration_ms: u64, speed_rate: f32) -> Option<u32> {
    if word_count == 0 || duration_ms < 250 {
        return None;
    }
    let effective_minutes = (duration_ms as f64 / 60_000.0) / f64::from(speed_rate.clamp(0.5, 2.0));
    if effective_minutes <= 0.0 {
        return None;
    }
    Some(
        (word_count as f64 / effective_minutes)
            .round()
            .clamp(20.0, 400.0) as u32,
    )
}

/// Compact step-by-step progress card for imports and Whisper transcription.
pub fn step_progress_card<'a>(
    steps: &[&'a str],
    active_step: usize,
    phase: f32,
) -> Element<'a, Message> {
    use iced::widget::{column, row};

    let mut items: Vec<Element<'a, Message>> = Vec::with_capacity(steps.len() * 2);
    for (idx, &label) in steps.iter().enumerate() {
        if idx > 0 {
            items.push(
                text("→")
                    .size(11)
                    .color(Color::from_rgb8(100, 116, 139))
                    .into(),
            );
        }
        let (glyph, col) = if idx < active_step {
            ("✓", Color::from_rgb8(52, 211, 153))
        } else if idx == active_step {
            ("●", Color::from_rgb8(56, 189, 248))
        } else {
            ("○", Color::from_rgb8(100, 116, 139))
        };
        items.push(text(format!("{glyph} {label}")).size(12).color(col).into());
    }

    container(
        column![
            row(items).spacing(8).align_y(Alignment::Center),
            loading_bar(phase, Color::from_rgb8(56, 189, 248)),
        ]
        .spacing(6),
    )
    .padding([9, 12])
    .width(Length::Fill)
    .style(panel_style(Color::from_rgb8(22, 28, 40)))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimates_phrase_wpm_with_speed_scaling() {
        assert_eq!(estimate_phrase_wpm(0, 3_000, 1.0), None);
        assert_eq!(estimate_phrase_wpm(4, 150, 1.0), None);
        assert_eq!(estimate_phrase_wpm(10, 3_000, 1.0), Some(200));
        assert_eq!(estimate_phrase_wpm(10, 3_000, 0.75), Some(150));
    }

    #[test]
    fn formats_human_durations_unambiguously() {
        assert_eq!(format_human_duration(45_000, UiLanguage::Ru), "45 сек");
        assert_eq!(format_human_duration(45_000, UiLanguage::En), "45s");
        assert_eq!(
            format_human_duration(645_300, UiLanguage::Ru),
            "10 мин 45 сек"
        );
        assert_eq!(format_human_duration(645_300, UiLanguage::En), "10m 45s");
        assert_eq!(
            format_human_duration(3_912_000, UiLanguage::Ru),
            "1 ч 5 мин 12 сек"
        );
        assert_eq!(
            format_human_duration(3_912_000, UiLanguage::En),
            "1h 5m 12s"
        );
    }
}
