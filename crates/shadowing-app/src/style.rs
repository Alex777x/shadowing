use iced::widget::canvas::{self, Frame, Geometry, Path};
use iced::widget::{button, container, row, space, text, text_input};
use iced::{
    Alignment, Border, Color, Element, Font, Length, Point, Rectangle, Renderer, Size, Theme, mouse,
};
use shadowing_core::UiLanguage;

use crate::app::{Message, Tab};

// ── Matte Graphite + Warm Studio Amber Design Tokens ─────────────────────────

pub const BG_DEEP: Color = Color::from_rgb8(15, 15, 16); // #0F0F10 — canvas, video well, mic well
pub const BG_PAGE: Color = Color::from_rgb8(20, 20, 21); // #141415 — app chrome, top/bottom bars
pub const BG_SURFACE: Color = Color::from_rgb8(25, 25, 27); // #19191B — panels and cards
pub const BG_RAISED: Color = Color::from_rgb8(35, 35, 38); // #232326 — controls, inputs, raised rows
pub const BG_ACTIVE: Color = Color::from_rgb8(43, 43, 47); // #2B2B2F — selected tabs, active toggles

pub const HAIRLINE: Color = Color::from_rgba8(237, 237, 237, 0.08);
pub const HAIRLINE_STRONG: Color = Color::from_rgba8(237, 237, 237, 0.16);

pub const TEXT_PRIMARY: Color = Color::from_rgb8(237, 237, 237); // #EDEDED
pub const TEXT_SECONDARY: Color = Color::from_rgb8(161, 161, 166); // #A1A1A6
pub const TEXT_MUTED: Color = Color::from_rgb8(120, 120, 126); // #78787E

pub const ACCENT: Color = Color::from_rgb8(229, 154, 60); // #E59A3C — warm studio amber
pub const ACCENT_SOFT: Color = Color::from_rgba8(229, 154, 60, 0.14);
pub const NATIVE_VOICE: Color = Color::from_rgb8(123, 150, 178); // #7B96B2 — muted cool reference

pub const SEMANTIC_OK: Color = Color::from_rgb8(76, 195, 138); // #4CC38A
pub const SEMANTIC_WARN: Color = Color::from_rgb8(229, 154, 60); // #E59A3C
pub const SEMANTIC_DANGER: Color = Color::from_rgb8(229, 72, 77); // #E5484D

pub const FONT_MEDIUM: Font = Font {
    weight: iced::font::Weight::Medium,
    ..Font::DEFAULT
};
pub const FONT_MONO: Font = Font::MONOSPACE;

pub const RADIUS_PANEL: f32 = 12.0;
pub const RADIUS_CARD: f32 = 8.0;
pub const RADIUS_CONTROL: f32 = 6.0;
pub const RADIUS_CHIP: f32 = 4.0;

pub fn studio_theme() -> Theme {
    Theme::custom(
        "Shadowing Studio",
        iced::theme::Palette {
            background: BG_PAGE,
            text: TEXT_PRIMARY,
            primary: ACCENT,
            success: SEMANTIC_OK,
            warning: SEMANTIC_WARN,
            danger: SEMANTIC_DANGER,
        },
    )
}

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
        SEMANTIC_OK
    } else if score >= 60.0 {
        SEMANTIC_WARN
    } else {
        SEMANTIC_DANGER
    }
}

pub fn pace_color(pace: f32) -> Color {
    if (0.85..=1.18).contains(&pace) {
        SEMANTIC_OK
    } else if (0.70..=1.35).contains(&pace) {
        SEMANTIC_WARN
    } else {
        SEMANTIC_DANGER
    }
}

fn shift_color(c: Color, delta: f32) -> Color {
    Color {
        r: (c.r + delta).clamp(0.0, 1.0),
        g: (c.g + delta).clamp(0.0, 1.0),
        b: (c.b + delta).clamp(0.0, 1.0),
        a: c.a,
    }
}

pub fn tab_button(label: &str, target: Tab, current: Tab) -> Element<'_, Message> {
    let active = target == current;
    let label_el = text(label)
        .size(13)
        .font(if active { FONT_MEDIUM } else { Font::DEFAULT });
    button(label_el)
        .on_press(Message::SwitchTab(target))
        .padding([4, 12])
        .style(move |_theme, status| {
            let bg = if active {
                BG_ACTIVE
            } else {
                match status {
                    button::Status::Hovered => BG_RAISED,
                    button::Status::Pressed => BG_SURFACE,
                    _ => Color::TRANSPARENT,
                }
            };
            let text_color = if active {
                TEXT_PRIMARY
            } else {
                match status {
                    button::Status::Hovered => TEXT_PRIMARY,
                    _ => TEXT_SECONDARY,
                }
            };
            button::Style {
                background: Some(bg.into()),
                text_color,
                border: Border {
                    radius: RADIUS_CONTROL.into(),
                    width: if active { 1.0 } else { 0.0 },
                    color: if active {
                        HAIRLINE_STRONG
                    } else {
                        Color::TRANSPARENT
                    },
                },
                ..button::Style::default()
            }
        })
        .into()
}

pub fn selectable_btn(label: String, active: bool, msg: Message) -> Element<'static, Message> {
    selectable_btn_inner(label, active, msg, [4, 8], 12.0, Font::DEFAULT)
}

pub fn selectable_btn_mono(label: String, active: bool, msg: Message) -> Element<'static, Message> {
    selectable_btn_inner(label, active, msg, [4, 8], 12.0, FONT_MONO)
}

pub fn selectable_btn_transport(
    label: String,
    active: bool,
    msg: Message,
) -> Element<'static, Message> {
    selectable_btn_inner(label, active, msg, [8, 12], 13.0, Font::DEFAULT)
}

fn selectable_btn_inner(
    label: String,
    active: bool,
    msg: Message,
    padding: [u16; 2],
    size: f32,
    font: Font,
) -> Element<'static, Message> {
    let base = if active { BG_ACTIVE } else { BG_RAISED };
    let border_col = if active { HAIRLINE_STRONG } else { HAIRLINE };
    let txt_font = if active && font == Font::DEFAULT {
        FONT_MEDIUM
    } else {
        font
    };
    button(text(label).size(size).font(txt_font))
        .on_press(msg)
        .padding(padding)
        .style(move |_theme, status| {
            let bg = match status {
                button::Status::Active => base,
                button::Status::Hovered => shift_color(base, 0.04),
                button::Status::Pressed => shift_color(base, -0.02),
                button::Status::Disabled => Color { a: 0.45, ..base },
            };
            let text_color = match status {
                button::Status::Disabled => TEXT_MUTED,
                _ if active => TEXT_PRIMARY,
                button::Status::Hovered => TEXT_PRIMARY,
                _ => TEXT_SECONDARY,
            };
            button::Style {
                background: Some(bg.into()),
                text_color,
                border: Border {
                    radius: RADIUS_CONTROL.into(),
                    width: 1.0,
                    color: if matches!(status, button::Status::Hovered) {
                        HAIRLINE_STRONG
                    } else {
                        border_col
                    },
                },
                ..button::Style::default()
            }
        })
        .into()
}

/// Primary button on dark matte graphite: crisp off-white fill with dark ink.
pub fn primary_btn_style(_theme: &Theme, status: button::Status) -> button::Style {
    let (bg, text_color) = match status {
        button::Status::Active => (TEXT_PRIMARY, BG_PAGE),
        button::Status::Hovered => (Color::from_rgb8(220, 220, 224), BG_PAGE),
        button::Status::Pressed => (Color::from_rgb8(200, 200, 206), BG_PAGE),
        button::Status::Disabled => (
            Color {
                a: 0.35,
                ..TEXT_PRIMARY
            },
            BG_PAGE,
        ),
    };
    button::Style {
        background: Some(bg.into()),
        text_color,
        border: Border {
            radius: RADIUS_CONTROL.into(),
            width: 0.0,
            color: Color::TRANSPARENT,
        },
        ..button::Style::default()
    }
}

/// Subtle warm-amber tinted control for armed/waiting recording states.
pub fn accent_btn_style(_theme: &Theme, status: button::Status) -> button::Style {
    let bg = match status {
        button::Status::Active => ACCENT_SOFT,
        button::Status::Hovered => Color { a: 0.22, ..ACCENT },
        button::Status::Pressed => Color { a: 0.28, ..ACCENT },
        button::Status::Disabled => Color { a: 0.08, ..ACCENT },
    };
    button::Style {
        background: Some(bg.into()),
        text_color: ACCENT,
        border: Border {
            radius: RADIUS_CONTROL.into(),
            width: 1.0,
            color: Color { a: 0.45, ..ACCENT },
        },
        ..button::Style::default()
    }
}

/// Matte danger button reserved for live recording and explicit delete actions.
pub fn danger_btn_style(_theme: &Theme, status: button::Status) -> button::Style {
    let bg = match status {
        button::Status::Active => SEMANTIC_DANGER,
        button::Status::Hovered => shift_color(SEMANTIC_DANGER, 0.05),
        button::Status::Pressed => shift_color(SEMANTIC_DANGER, -0.05),
        button::Status::Disabled => Color {
            a: 0.40,
            ..SEMANTIC_DANGER
        },
    };
    button::Style {
        background: Some(bg.into()),
        text_color: Color::WHITE,
        border: Border {
            radius: RADIUS_CONTROL.into(),
            width: 1.0,
            color: Color::from_rgba8(255, 255, 255, 0.12),
        },
        ..button::Style::default()
    }
}

/// Quiet destructive button for list rows so red does not shout across the screen.
pub fn subtle_danger_btn_style(_theme: &Theme, status: button::Status) -> button::Style {
    let (bg, text_color, border_color) = match status {
        button::Status::Active => (Color::TRANSPARENT, TEXT_MUTED, HAIRLINE),
        button::Status::Hovered => (
            Color {
                a: 0.14,
                ..SEMANTIC_DANGER
            },
            SEMANTIC_DANGER,
            Color {
                a: 0.35,
                ..SEMANTIC_DANGER
            },
        ),
        button::Status::Pressed => (
            Color {
                a: 0.22,
                ..SEMANTIC_DANGER
            },
            SEMANTIC_DANGER,
            Color {
                a: 0.45,
                ..SEMANTIC_DANGER
            },
        ),
        button::Status::Disabled => (Color::TRANSPARENT, TEXT_MUTED, HAIRLINE),
    };
    button::Style {
        background: Some(bg.into()),
        text_color,
        border: Border {
            radius: RADIUS_CONTROL.into(),
            width: 1.0,
            color: border_color,
        },
        ..button::Style::default()
    }
}

/// Secondary raised surface button with hairline border.
pub fn ghost_btn_style(_theme: &Theme, status: button::Status) -> button::Style {
    let (bg, border_color, text_color) = match status {
        button::Status::Active => (BG_RAISED, HAIRLINE, TEXT_PRIMARY),
        button::Status::Hovered => (BG_ACTIVE, HAIRLINE_STRONG, TEXT_PRIMARY),
        button::Status::Pressed => (shift_color(BG_RAISED, -0.02), HAIRLINE_STRONG, TEXT_PRIMARY),
        button::Status::Disabled => (
            Color {
                a: 0.45,
                ..BG_RAISED
            },
            HAIRLINE,
            TEXT_MUTED,
        ),
    };
    button::Style {
        background: Some(bg.into()),
        text_color,
        border: Border {
            radius: RADIUS_CONTROL.into(),
            width: 1.0,
            color: border_color,
        },
        ..button::Style::default()
    }
}

/// Transparent utility button (language switch, close icons, secondary inline actions).
pub fn subtle_btn_style(_theme: &Theme, status: button::Status) -> button::Style {
    let (bg, text_color) = match status {
        button::Status::Active => (Color::TRANSPARENT, TEXT_SECONDARY),
        button::Status::Hovered => (BG_RAISED, TEXT_PRIMARY),
        button::Status::Pressed => (BG_ACTIVE, TEXT_PRIMARY),
        button::Status::Disabled => (Color::TRANSPARENT, TEXT_MUTED),
    };
    button::Style {
        background: Some(bg.into()),
        text_color,
        border: Border {
            radius: RADIUS_CONTROL.into(),
            width: 0.0,
            color: Color::TRANSPARENT,
        },
        ..button::Style::default()
    }
}

pub fn text_input_style(_theme: &Theme, status: text_input::Status) -> text_input::Style {
    let (bg, border_color) = match status {
        text_input::Status::Active => (BG_DEEP, HAIRLINE),
        text_input::Status::Hovered => (BG_DEEP, HAIRLINE_STRONG),
        text_input::Status::Focused { .. } => (BG_DEEP, Color { a: 0.75, ..ACCENT }),
        text_input::Status::Disabled => (BG_SURFACE, HAIRLINE),
    };
    text_input::Style {
        background: bg.into(),
        border: Border {
            radius: RADIUS_CARD.into(),
            width: 1.0,
            color: border_color,
        },
        icon: TEXT_MUTED,
        placeholder: TEXT_MUTED,
        value: TEXT_PRIMARY,
        selection: ACCENT_SOFT,
    }
}

pub fn segment_row_style(is_active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    let base = if is_active { BG_RAISED } else { BG_SURFACE };
    let border_col = if is_active {
        Color { a: 0.55, ..ACCENT }
    } else {
        HAIRLINE
    };
    move |_theme, status| {
        let bg = match status {
            button::Status::Active => base,
            button::Status::Hovered => BG_RAISED,
            button::Status::Pressed => BG_ACTIVE,
            button::Status::Disabled => Color { a: 0.5, ..base },
        };
        let border = if matches!(status, button::Status::Hovered) && !is_active {
            HAIRLINE_STRONG
        } else {
            border_col
        };
        button::Style {
            background: Some(bg.into()),
            text_color: TEXT_PRIMARY,
            border: Border {
                radius: RADIUS_CARD.into(),
                width: 1.0,
                color: border,
            },
            ..button::Style::default()
        }
    }
}

/// Quiet tactile metric chip: semantic dot + muted label + monospace primary figure.
pub fn metric_chip<'a>(
    label: &'a str,
    value: String,
    accent: Color,
    active: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let base_bg = if active { BG_ACTIVE } else { BG_RAISED };
    let border_col = if active {
        Color { a: 0.55, ..accent }
    } else {
        HAIRLINE
    };
    button(
        row![
            status_dot(accent),
            text(label).size(12).color(TEXT_SECONDARY),
            text(value).size(13).font(FONT_MONO).color(TEXT_PRIMARY),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .on_press(on_press)
    .padding([4, 10])
    .style(move |_theme, status| {
        let bg = match status {
            button::Status::Hovered => BG_ACTIVE,
            button::Status::Pressed => shift_color(BG_ACTIVE, -0.02),
            _ => base_bg,
        };
        let border = if matches!(status, button::Status::Hovered) && !active {
            HAIRLINE_STRONG
        } else {
            border_col
        };
        button::Style {
            background: Some(bg.into()),
            text_color: TEXT_PRIMARY,
            border: Border {
                radius: RADIUS_CONTROL.into(),
                width: 1.0,
                color: border,
            },
            ..button::Style::default()
        }
    })
    .into()
}

/// Miniature hardware keycap signature component (`4px` radius, hairline border, mono label).
pub fn keycap<'a>(label: &'a str) -> Element<'a, Message> {
    container(text(label).size(11).font(FONT_MONO).color(TEXT_SECONDARY))
        .padding([2, 6])
        .style(|_theme| container::Style {
            background: Some(BG_RAISED.into()),
            border: Border {
                radius: RADIUS_CHIP.into(),
                width: 1.0,
                color: HAIRLINE_STRONG,
            },
            ..container::Style::default()
        })
        .into()
}

/// Compact 6×6 semantic status dot.
pub fn status_dot(color: Color) -> Element<'static, Message> {
    container(space())
        .width(Length::Fixed(6.0))
        .height(Length::Fixed(6.0))
        .style(move |_theme| container::Style {
            background: Some(color.into()),
            border: Border {
                radius: 3.0.into(),
                ..Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

/// Crisp 1px horizontal hairline divider.
pub fn hairline_divider() -> Element<'static, Message> {
    container(space())
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .style(|_theme| container::Style {
            background: Some(HAIRLINE.into()),
            ..container::Style::default()
        })
        .into()
}

pub fn panel_style(bg: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(bg.into()),
        border: Border {
            radius: RADIUS_PANEL.into(),
            width: 1.0,
            color: HAIRLINE,
        },
        ..container::Style::default()
    }
}

pub fn card_style(bg: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(bg.into()),
        border: Border {
            radius: RADIUS_CARD.into(),
            width: 1.0,
            color: HAIRLINE,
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
        let radius = (h * 0.5).into();

        // Matte track background.
        let track = Path::rounded_rectangle(Point::ORIGIN, Size::new(w, h), radius);
        frame.fill(&track, BG_RAISED);

        // Clean solid oscillating indicator bar (no glow halo).
        let seg_w = (w * 0.28).clamp(32.0, w.max(32.0));
        let travel = (w - seg_w).max(0.0);
        let t = (self.phase * std::f32::consts::TAU).sin() * 0.5 + 0.5;
        let x = travel * t;

        let bar = Path::rounded_rectangle(Point::new(x, 0.0), Size::new(seg_w, h), radius);
        frame.fill(&bar, self.accent);

        vec![frame.into_geometry()]
    }
}

/// Clean indeterminate 4px progress bar for async media loading and DSP analysis.
pub fn loading_bar(phase: f32, accent: Color) -> Element<'static, Message> {
    iced::widget::canvas(PulseBarCanvas { phase, accent })
        .width(Length::Fill)
        .height(Length::Fixed(4.0))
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
    use iced::widget::column;

    let mut items: Vec<Element<'a, Message>> = Vec::with_capacity(steps.len() * 2);
    for (idx, &label) in steps.iter().enumerate() {
        if idx > 0 {
            items.push(text("→").size(11).color(TEXT_MUTED).into());
        }
        let (dot_col, txt_col) = if idx < active_step {
            (SEMANTIC_OK, TEXT_SECONDARY)
        } else if idx == active_step {
            (ACCENT, TEXT_PRIMARY)
        } else {
            (TEXT_MUTED, TEXT_MUTED)
        };
        items.push(
            row![status_dot(dot_col), text(label).size(12).color(txt_col),]
                .spacing(6)
                .align_y(Alignment::Center)
                .into(),
        );
    }

    container(
        column![
            row(items).spacing(12).align_y(Alignment::Center),
            loading_bar(phase, ACCENT),
        ]
        .spacing(8),
    )
    .padding([12, 16])
    .width(Length::Fill)
    .style(card_style(BG_SURFACE))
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
