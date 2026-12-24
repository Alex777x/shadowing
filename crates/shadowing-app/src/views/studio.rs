use std::sync::atomic::Ordering;

use iced::widget::{
    button, canvas, column, container, image, row, scrollable, space, text, text_input, tooltip,
};
use iced::{Alignment, Border, Color, Element, Length};
use shadowing_dict::TARGET_LANGUAGES;
use shadowing_dsp::{PitchDirection, StressLevel};

use crate::app::{
    ActiveJobKind, BlindMode, ListenMode, Message, PracticeMode, RecordStartMode, RecordingPhase,
    ShadowingApp,
};
use crate::canvas_deck::{
    ComparisonDeckCanvas, DeckViewMode, LiveMicWaveCanvas, MasteryBarCanvas, MicWaveMode,
};
use crate::coaching::{MetricKind, build_metric_feedback};
use crate::style::{
    colored_score_badge, danger_btn_style, estimate_phrase_wpm, format_duration_short, format_ms,
    ghost_btn_style, loading_bar, pace_color, panel_style, primary_btn_style, score_color,
    segment_row_style, selectable_btn, step_progress_card,
};

impl ShadowingApp {
    pub(crate) fn view_studio(&self) -> Element<'_, Message> {
        let s = self.ui_lang.strings();
        let Some(media) = &self.active_media else {
            return container(text(s.no_media_selected).size(16))
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .into();
        };

        let active_seg = self.segments.get(self.active_segment_idx);
        let pos_ms = self.clock.position_ms();

        // Phrase counter & timing header above viewport.
        let phrase_header = if let Some(seg) = active_seg {
            let dur_str = format_duration_short(seg.end_ms.saturating_sub(seg.start_ms));
            row![
                text(format!(
                    "{} {} / {}",
                    s.lbl_phrase_counter,
                    self.active_segment_idx + 1,
                    self.segments.len()
                ))
                .size(12)
                .color(Color::from_rgb8(148, 163, 184)),
                space::horizontal(),
                text(format!(
                    "{} → {} ({dur_str})",
                    format_ms(seg.start_ms),
                    format_ms(seg.end_ms)
                ))
                .size(12)
                .color(Color::from_rgb8(148, 163, 184)),
            ]
            .align_y(Alignment::Center)
        } else {
            row![
                text(&media.title)
                    .size(12)
                    .color(Color::from_rgb8(148, 163, 184)),
            ]
        };

        // Top-Left: Loading card, Video viewport, or Audio Studio card.
        let viewport: Element<'_, Message> = if let Some(loading_title) = &self.loading_media {
            container(
                column![
                    text(loading_title).size(16).color(Color::WHITE),
                    text(s.lbl_loading_media)
                        .size(13)
                        .color(Color::from_rgb8(125, 211, 252)),
                    container(loading_bar(
                        self.spinner_phase,
                        Color::from_rgb8(56, 189, 248)
                    ))
                    .max_width(340),
                ]
                .spacing(12)
                .align_x(Alignment::Center),
            )
            .height(268)
            .width(Length::Fill)
            .padding(24)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(panel_style(Color::from_rgb8(16, 20, 29)))
            .into()
        } else if let Some(handle) = &self.current_frame {
            container(
                image(handle.clone())
                    .width(Length::Fill)
                    .height(Length::Fill),
            )
            .height(268)
            .width(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(panel_style(Color::from_rgb8(10, 12, 18)))
            .into()
        } else {
            let body: Element<'_, Message> = match self.blind_mode {
                BlindMode::AudioOnly => text("••• Audio Only (B) •••")
                    .size(17)
                    .color(Color::from_rgb8(148, 163, 184))
                    .into(),
                BlindMode::Masked | BlindMode::Off => self.render_active_caption_strip(pos_ms),
            };
            container(
                column![
                    text(&media.title)
                        .size(14)
                        .color(Color::from_rgb8(148, 163, 184)),
                    body,
                    text(format_ms(pos_ms))
                        .size(13)
                        .color(Color::from_rgb8(125, 211, 252)),
                ]
                .spacing(12)
                .align_x(Alignment::Center),
            )
            .height(248)
            .width(Length::Fill)
            .padding(18)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(panel_style(Color::from_rgb8(16, 20, 29)))
            .into()
        };

        let is_mic_live = matches!(
            self.recording_phase,
            RecordingPhase::WaitingForVoice { .. } | RecordingPhase::Active { .. }
        );
        let play_label = if self.clock.is_playing() {
            s.btn_pause
        } else {
            s.btn_play
        };
        let loop_label = if self.loop_enabled {
            s.btn_loop_on
        } else {
            s.btn_loop_off
        };
        let media_ready = self.loading_media.is_none();
        let rec_btn = match self.recording_phase {
            RecordingPhase::CountIn { started_at } => {
                let elapsed = started_at.elapsed().as_millis() as u64;
                let number = 3_u8.saturating_sub((elapsed / 450).min(2) as u8);
                let lbl = format!("{number}…  {}", s.btn_record_cancel);
                button(text(lbl).size(13))
                    .on_press(Message::ToggleRecord)
                    .padding([6, 12])
                    .style(danger_btn_style)
            }
            RecordingPhase::WaitingForVoice { .. } => {
                let lbl = format!("● {}", s.lbl_waiting_voice_badge);
                button(text(lbl).size(13))
                    .on_press(Message::ToggleRecord)
                    .padding([6, 12])
                    .style(primary_btn_style)
            }
            RecordingPhase::Active { guide_started_at } => {
                let elapsed = guide_started_at.elapsed().as_millis() as u64;
                let lbl = format!("● {} {}", s.lbl_recording_badge, format_ms(elapsed));
                button(text(lbl).size(13))
                    .on_press(Message::ToggleRecord)
                    .padding([6, 12])
                    .style(danger_btn_style)
            }
            RecordingPhase::Idle => button(text(s.btn_record_start).size(13))
                .on_press_maybe(media_ready.then_some(Message::ToggleRecord))
                .padding([6, 12])
                .style(ghost_btn_style),
        };

        let transport_row = row![
            button(text(s.btn_prev).size(13))
                .on_press(Message::PrevSegment)
                .padding([6, 10])
                .style(ghost_btn_style),
            button(text(play_label).size(13))
                .on_press_maybe(media_ready.then_some(Message::TogglePlayPause))
                .padding([6, 16])
                .style(primary_btn_style),
            button(text(s.btn_next).size(13))
                .on_press(Message::NextSegment)
                .padding([6, 10])
                .style(ghost_btn_style),
            selectable_btn(
                loop_label.to_string(),
                self.loop_enabled,
                Message::ToggleLoop
            ),
            rec_btn,
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let speed_buttons = [0.75_f32, 0.85, 1.0, 1.25].into_iter().map(|spd| {
            let active = (self.speed_rate - spd).abs() < 0.01;
            let lbl = format!("{spd:.2}x");
            selectable_btn(lbl, active, Message::SetSpeed(spd))
        });
        let wpm_badge: Option<Element<'_, Message>> = active_seg.and_then(|seg| {
            let words = seg.text.split_whitespace().count();
            let dur = seg.end_ms.saturating_sub(seg.start_ms);
            estimate_phrase_wpm(words, dur, self.speed_rate).map(|wpm| {
                text(format!("~{wpm} WPM"))
                    .size(11)
                    .color(Color::from_rgb8(125, 211, 252))
                    .into()
            })
        });
        let mut speed_row = row![text(s.lbl_speed).size(12), row(speed_buttons).spacing(4)]
            .spacing(6)
            .align_y(Alignment::Center);
        if let Some(badge) = wpm_badge {
            speed_row = speed_row.push(badge);
        }
        let speed_and_mode = row![
            speed_row,
            space::horizontal(),
            selectable_btn(
                s.mode_phrase.to_string(),
                self.practice_mode == PracticeMode::Phrase,
                Message::SetPracticeMode(PracticeMode::Phrase),
            ),
            selectable_btn(
                s.mode_stream.to_string(),
                self.practice_mode == PracticeMode::Stream,
                Message::SetPracticeMode(PracticeMode::Stream),
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        let media_id_for_subs = media.id.clone();
        let listen_row = row![
            selectable_btn(
                s.listen_native.to_string(),
                self.listen_mode == ListenMode::Native,
                Message::SetListenMode(ListenMode::Native),
            ),
            selectable_btn(
                s.listen_take.to_string(),
                self.listen_mode == ListenMode::UserTake,
                Message::SetListenMode(ListenMode::UserTake),
            ),
            selectable_btn(
                s.listen_ab.to_string(),
                self.listen_mode == ListenMode::AbCompare,
                Message::SetListenMode(ListenMode::AbCompare),
            ),
            space::horizontal(),
            button(text(s.btn_import_subs).size(12))
                .on_press_maybe(
                    (!self.busy).then_some(Message::ImportSubtitlesClicked(media_id_for_subs)),
                )
                .padding([6, 9])
                .style(ghost_btn_style),
            button(text(s.btn_transcribe).size(12))
                .on_press_maybe((!self.busy).then_some(Message::TranscribeCurrentClicked))
                .padding([6, 9])
                .style(ghost_btn_style),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        let rec_mode_row = row![
            text(s.lbl_record_start)
                .size(12)
                .color(Color::from_rgb8(148, 163, 184)),
            selectable_btn(
                s.rec_mode_count_in.to_string(),
                self.record_start_mode == RecordStartMode::CountIn,
                Message::SetRecordStartMode(RecordStartMode::CountIn),
            ),
            selectable_btn(
                s.rec_mode_voice.to_string(),
                self.record_start_mode == RecordStartMode::Voice,
                Message::SetRecordStartMode(RecordStartMode::Voice),
            ),
            selectable_btn(
                s.rec_mode_instant.to_string(),
                self.record_start_mode == RecordStartMode::Instant,
                Message::SetRecordStartMode(RecordStartMode::Instant),
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        let mic_level = (self.clock.mic_rms() * 4.5).clamp(0.0, 1.0);
        let (mic_hint, mic_color) = if !is_mic_live {
            ("", Color::from_rgb8(148, 163, 184))
        } else if mic_level < 0.08 {
            (s.lbl_mic_quiet, Color::from_rgb8(245, 158, 11))
        } else if mic_level > 0.85 {
            (s.lbl_mic_hot, Color::from_rgb8(248, 113, 113))
        } else {
            (s.lbl_mic_good, Color::from_rgb8(52, 211, 153))
        };
        let mic_label = if mic_hint.is_empty() {
            s.lbl_mic_level.to_string()
        } else {
            format!("{} ({mic_hint})", s.lbl_mic_level)
        };
        let mic_mode = match self.recording_phase {
            RecordingPhase::CountIn { .. } => MicWaveMode::CountIn,
            RecordingPhase::WaitingForVoice { .. } => MicWaveMode::WaitingForVoice,
            RecordingPhase::Active { .. } => MicWaveMode::Active,
            RecordingPhase::Idle => MicWaveMode::Idle,
        };
        let mic_row = row![
            text(mic_label).size(12).color(mic_color),
            canvas(LiveMicWaveCanvas {
                samples: &self.mic_wave_history,
                mode: mic_mode,
                phase: self.spinner_phase,
            })
            .width(Length::Fill)
            .height(Length::Fixed(24.0)),
        ]
        .spacing(10)
        .align_y(Alignment::Center);

        let left_panel = container(
            column![
                phrase_header,
                viewport,
                transport_row,
                speed_and_mode,
                listen_row,
                rec_mode_row,
                mic_row
            ]
            .spacing(8),
        )
        .width(Length::FillPortion(5))
        .padding(12)
        .style(panel_style(Color::from_rgb8(24, 29, 40)));

        // Top-Right: Subtitles toolbar (Full phrase + Blind Mode + Search), Translation card, and list.
        let blind_label = match self.blind_mode {
            BlindMode::Off => format!("Blind: {}", s.blind_off),
            BlindMode::Masked => format!("Blind: {}", s.blind_blur),
            BlindMode::AudioOnly => format!("Blind: {}", s.blind_hidden),
        };
        let subtitle_header = row![
            text(s.lbl_subtitles).size(15),
            space::horizontal(),
            selectable_btn(
                if self.show_stress {
                    s.btn_stress_on.to_string()
                } else {
                    s.btn_stress_off.to_string()
                },
                self.show_stress,
                Message::ToggleStress,
            ),
            button(text(s.btn_translate_phrase).size(12))
                .on_press_maybe(active_seg.is_some().then_some(Message::TranslateFullPhrase))
                .padding([5, 9])
                .style(ghost_btn_style),
            selectable_btn(
                blind_label,
                self.blind_mode != BlindMode::Off,
                Message::CycleBlindMode,
            ),
            selectable_btn(
                if self.subtitle_search_open {
                    s.btn_close.to_string()
                } else {
                    s.btn_search.to_string()
                },
                self.subtitle_search_open,
                Message::ToggleSubtitleSearch,
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        let mastery_row: Option<Element<'_, Message>> = if !self.segments.is_empty() {
            let total = self.segments.len();
            let practiced = self.segment_take_summaries.len().min(total);
            let mastered = self
                .segment_take_summaries
                .values()
                .filter(|&&(_, best)| best >= 80.0)
                .count()
                .min(total);
            let celebrating = self.new_best_flash.is_some();
            let mut mrow = row![
                canvas(MasteryBarCanvas {
                    practiced_ratio: practiced as f32 / total as f32,
                    mastered_ratio: mastered as f32 / total as f32,
                    celebrating,
                })
                .width(Length::Fill)
                .height(Length::Fixed(6.0)),
                text(format!(
                    "{}: {mastered}/{total} ({practiced} {})",
                    s.lbl_mastery_progress, s.lbl_takes_short
                ))
                .size(11)
                .color(Color::from_rgb8(148, 163, 184)),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            if celebrating {
                mrow = mrow.push(
                    container(
                        text(s.lbl_new_best)
                            .size(11)
                            .color(Color::from_rgb8(110, 231, 183)),
                    )
                    .padding([2, 7])
                    .style(|_theme| container::Style {
                        background: Some(Color::from_rgba8(16, 185, 129, 0.22).into()),
                        border: Border {
                            radius: 8.0.into(),
                            width: 1.0,
                            color: Color::from_rgb8(52, 211, 153),
                        },
                        ..container::Style::default()
                    }),
                );
            }
            Some(mrow.into())
        } else {
            None
        };

        let query_norm = self.subtitle_query.trim().to_lowercase();
        let subtitles_body: Element<'_, Message> = if self.segments.is_empty() {
            container(text(s.no_segments).size(14)).padding(16).into()
        } else {
            let items = self
                .segments
                .iter()
                .enumerate()
                .filter(|(_, seg)| {
                    query_norm.is_empty() || seg.text.to_lowercase().contains(&query_norm)
                })
                .map(|(idx, seg)| {
                    let is_active = idx == self.active_segment_idx;
                    let dur_ms = seg.end_ms.saturating_sub(seg.start_ms);
                    let time_label = format!(
                        "#{}  •  {} → {} ({})",
                        idx + 1,
                        format_ms(seg.start_ms),
                        format_ms(seg.end_ms),
                        format_duration_short(dur_ms)
                    );

                    let summary_badge: Option<Element<'_, Message>> = self
                        .segment_take_summaries
                        .get(&seg.id)
                        .map(|&(count, best_score)| {
                            let col = score_color(best_score);
                            let bg = Color { a: 0.20, ..col };
                            container(
                                text(format!("{best_score:.0}% · {count}"))
                                    .size(11)
                                    .color(col),
                            )
                            .padding([2, 7])
                            .style(move |_theme| container::Style {
                                background: Some(bg.into()),
                                border: Border {
                                    radius: 10.0.into(),
                                    width: 1.0,
                                    color: Color { a: 0.5, ..col },
                                },
                                ..container::Style::default()
                            })
                            .into()
                        });

                    let mut meta_row = row![
                        text(time_label)
                            .size(11)
                            .color(Color::from_rgb8(148, 163, 184)),
                        space::horizontal(),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center);
                    if let Some(badge) = summary_badge {
                        meta_row = meta_row.push(badge);
                    }
                    if is_active && idx + 1 < self.segments.len() {
                        meta_row = meta_row.push(
                            button(text(s.btn_merge_next).size(11))
                                .on_press(Message::MergeWithNextSegment)
                                .padding([2, 7])
                                .style(ghost_btn_style),
                        );
                    }

                    let content_el: Element<'_, Message> =
                        if is_active && !self.active_tokens.is_empty() {
                            self.render_token_pills(pos_ms)
                        } else if self.blind_mode == BlindMode::AudioOnly {
                            text("••••••••••")
                                .size(13)
                                .color(Color::from_rgb8(100, 116, 139))
                                .into()
                        } else if self.blind_mode == BlindMode::Masked {
                            let masked = seg
                                .text
                                .split_whitespace()
                                .map(|w| "·".repeat(w.chars().count().clamp(2, 7)))
                                .collect::<Vec<_>>()
                                .join(" ");
                            text(masked)
                                .size(13)
                                .color(Color::from_rgb8(148, 163, 184))
                                .into()
                        } else {
                            text(&seg.text).size(14).into()
                        };

                    // Active segment is a `container` (not an outer `button`) so nested word buttons
                    // receive click & Shift+click events reliably in Iced.
                    if is_active {
                        container(column![meta_row, content_el].spacing(5))
                            .width(Length::Fill)
                            .padding(10)
                            .style(|_theme| container::Style {
                                background: Some(Color::from_rgb8(30, 44, 68).into()),
                                border: Border {
                                    radius: 6.0.into(),
                                    width: 1.5,
                                    color: Color::from_rgb8(56, 189, 248),
                                },
                                ..container::Style::default()
                            })
                            .into()
                    } else {
                        button(
                            container(column![meta_row, content_el].spacing(5))
                                .width(Length::Fill)
                                .padding(9),
                        )
                        .on_press(Message::SelectSegment(idx))
                        .width(Length::Fill)
                        .style(segment_row_style(false))
                        .into()
                    }
                });

            scrollable(column(items).spacing(6))
                .id(self.subtitles_scroll_id.clone())
                .height(Length::Fill)
                .into()
        };

        let mut right_col = column![subtitle_header].spacing(8);
        if let Some(mrow) = mastery_row {
            right_col = right_col.push(mrow);
        }
        if self.busy && self.active_job_kind == Some(ActiveJobKind::WhisperTranscribe) {
            let stage = usize::from(self.job_stage.load(Ordering::Relaxed));
            right_col = right_col.push(step_progress_card(
                &[s.step_whisper_run, s.step_save_phrases],
                stage,
                self.spinner_phase,
            ));
        }
        if self.subtitle_search_open {
            right_col = right_col.push(
                row![
                    text_input(s.search_placeholder, &self.subtitle_query)
                        .id(self.subtitle_search_id.clone())
                        .on_input(Message::SubtitleQueryChanged)
                        .padding([6, 10])
                        .size(13)
                        .width(Length::Fill),
                    button(text("×").size(14))
                        .on_press(Message::ClearSubtitleSearch)
                        .padding([5, 10])
                        .style(ghost_btn_style),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }

        if let Some(card) = self.view_translation_card() {
            right_col = right_col.push(card);
        } else if active_seg.is_some() && !self.active_tokens.is_empty() {
            let hint_text = if self.show_stress && self.blind_mode == BlindMode::Off {
                s.hint_prosody
            } else {
                s.hint_word_translate
            };
            right_col = right_col.push(
                text(hint_text)
                    .size(11)
                    .color(Color::from_rgb8(100, 116, 139)),
            );
        }

        right_col = right_col.push(subtitles_body);

        let right_panel = container(right_col)
            .width(Length::FillPortion(5))
            .height(Length::Fill)
            .padding(12)
            .style(panel_style(Color::from_rgb8(24, 29, 40)));

        let top_split = row![left_panel, right_panel]
            .spacing(12)
            .height(Length::FillPortion(6));

        // Bottom Deck: Interactive color-coded score badges + view mode switcher + canvas.
        let view_switcher = row![
            selectable_btn(
                s.deck_mode_all.to_string(),
                self.deck_view_mode == DeckViewMode::All,
                Message::SetDeckViewMode(DeckViewMode::All),
            ),
            selectable_btn(
                s.deck_mode_rhythm.to_string(),
                self.deck_view_mode == DeckViewMode::Rhythm,
                Message::SetDeckViewMode(DeckViewMode::Rhythm),
            ),
            selectable_btn(
                s.deck_mode_melody.to_string(),
                self.deck_view_mode == DeckViewMode::Melody,
                Message::SetDeckViewMode(DeckViewMode::Melody),
            ),
        ]
        .spacing(4);

        let (score_bar, coaching_card) = if let Some(take) = self.takes.get(self.selected_take_idx)
        {
            let take_pills = self.takes.iter().enumerate().take(6).map(|(i, _)| {
                let label = format!("#{}", self.takes.len() - i);
                selectable_btn(label, i == self.selected_take_idx, Message::SelectTake(i))
            });
            let comp = self.deck_data.comparison.as_ref();

            let int_accent = score_color(take.intonation_score);
            let rhy_accent = score_color(take.rhythm_score);
            let pace_accent = pace_color(take.pace_ratio);

            let int_fb = build_metric_feedback(MetricKind::Intonation, take, comp, self.ui_lang);
            let rhy_fb = build_metric_feedback(MetricKind::Rhythm, take, comp, self.ui_lang);
            let pace_fb = build_metric_feedback(MetricKind::Pace, take, comp, self.ui_lang);

            let badge_with_tooltip = |label: &'static str,
                                      val: String,
                                      accent: Color,
                                      kind: MetricKind,
                                      fb: crate::coaching::MetricFeedback|
             -> Element<'_, Message> {
                let badge = colored_score_badge(
                    label,
                    val,
                    accent,
                    self.selected_metric_help == Some(kind),
                    Message::ToggleMetricHelp(kind),
                );
                let tip_card = container(
                    column![
                        text(fb.title).size(13).color(accent),
                        text(fb.diagnosis).size(12).color(Color::WHITE),
                        text(fb.tip).size(12).color(Color::from_rgb8(186, 230, 253)),
                        text(fb.what_it_is)
                            .size(11)
                            .color(Color::from_rgb8(148, 163, 184)),
                    ]
                    .spacing(5)
                    .max_width(360),
                )
                .padding([10, 12])
                .style(move |_theme| container::Style {
                    background: Some(Color::from_rgb8(15, 20, 30).into()),
                    border: Border {
                        radius: 8.0.into(),
                        width: 1.0,
                        color: Color { a: 0.75, ..accent },
                    },
                    ..container::Style::default()
                });
                tooltip(badge, tip_card, tooltip::Position::Top)
                    .gap(8.0)
                    .snap_within_viewport(true)
                    .into()
            };

            let pinned: Option<Element<'_, Message>> = self.selected_metric_help.map(|kind| {
                let (fb, accent) = match kind {
                    MetricKind::Intonation => (
                        build_metric_feedback(MetricKind::Intonation, take, comp, self.ui_lang),
                        int_accent,
                    ),
                    MetricKind::Rhythm => (
                        build_metric_feedback(MetricKind::Rhythm, take, comp, self.ui_lang),
                        rhy_accent,
                    ),
                    MetricKind::Pace => (
                        build_metric_feedback(MetricKind::Pace, take, comp, self.ui_lang),
                        pace_accent,
                    ),
                };
                container(
                    column![
                        row![
                            text(fb.title).size(13).color(accent),
                            space::horizontal(),
                            button(text("×").size(13))
                                .on_press(Message::CloseMetricHelp)
                                .padding([1, 7])
                                .style(ghost_btn_style),
                        ]
                        .align_y(Alignment::Center),
                        text(fb.diagnosis).size(12).color(Color::WHITE),
                        text(fb.tip).size(12).color(Color::from_rgb8(186, 230, 253)),
                        text(fb.what_it_is)
                            .size(11)
                            .color(Color::from_rgb8(148, 163, 184)),
                    ]
                    .spacing(4),
                )
                .width(Length::Fill)
                .padding([8, 12])
                .style(move |_theme| container::Style {
                    background: Some(Color::from_rgb8(17, 23, 34).into()),
                    border: Border {
                        radius: 6.0.into(),
                        width: 1.0,
                        color: Color { a: 0.70, ..accent },
                    },
                    ..container::Style::default()
                })
                .into()
            });

            let bar = row![
                badge_with_tooltip(
                    s.lbl_intonation,
                    format!("{:.0}%", take.intonation_score),
                    int_accent,
                    MetricKind::Intonation,
                    int_fb,
                ),
                badge_with_tooltip(
                    s.lbl_rhythm,
                    format!("{:.0}%", take.rhythm_score),
                    rhy_accent,
                    MetricKind::Rhythm,
                    rhy_fb,
                ),
                badge_with_tooltip(
                    s.lbl_pace,
                    format!("{:.2}x", take.pace_ratio),
                    pace_accent,
                    MetricKind::Pace,
                    pace_fb,
                ),
                text(format_duration_short(take.duration_ms))
                    .size(12)
                    .color(Color::from_rgb8(148, 163, 184)),
                space::horizontal(),
                view_switcher,
                row(take_pills).spacing(4),
                button(text(format!("× {}", s.btn_delete_take)).size(12))
                    .on_press(Message::DeleteSelectedTake)
                    .padding([5, 9])
                    .style(ghost_btn_style),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            (bar, pinned)
        } else {
            let bar = row![
                text(s.no_takes)
                    .size(13)
                    .color(Color::from_rgb8(148, 163, 184)),
                space::horizontal(),
                view_switcher,
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            (bar, None)
        };

        let deck_canvas = canvas(ComparisonDeckCanvas {
            data: &self.deck_data,
            cache: &self.deck_cache,
            view_mode: self.deck_view_mode,
            native_label: s.canvas_legend_native,
            user_label: s.canvas_legend_take,
            legend_hint: s.canvas_legend_hint,
            axis_high: s.canvas_axis_high,
            axis_mid: s.canvas_axis_mid,
            axis_low: s.canvas_axis_low,
            seek_hint: s.canvas_click_seek_hint,
            count_in_hint: s.canvas_count_in_hint,
            waiting_voice_hint: s.canvas_waiting_voice_hint,
        })
        .width(Length::Fill)
        .height(Length::Fill);

        let mut bottom_col = column![score_bar].spacing(8);
        if self.deck_loading || self.loading_media.is_some() {
            let label = if self.loading_media.is_some() {
                s.lbl_loading_media
            } else {
                s.lbl_analyzing_deck
            };
            bottom_col = bottom_col.push(
                column![
                    text(label).size(11).color(Color::from_rgb8(125, 211, 252)),
                    loading_bar(self.spinner_phase, Color::from_rgb8(56, 189, 248)),
                ]
                .spacing(4),
            );
        }
        if let Some(card) = coaching_card {
            bottom_col = bottom_col.push(card);
        }
        bottom_col = bottom_col.push(deck_canvas);

        let bottom_deck = container(bottom_col)
            .height(Length::FillPortion(4))
            .width(Length::Fill)
            .padding(12)
            .style(panel_style(Color::from_rgb8(24, 29, 40)));

        column![top_split, bottom_deck].spacing(12).into()
    }

    fn view_translation_card(&self) -> Option<Element<'_, Message>> {
        if !self.translation_loading
            && self.translation_result.is_none()
            && self.translation_error.is_none()
        {
            return None;
        }
        let s = self.ui_lang.strings();

        let lang_pills = TARGET_LANGUAGES.iter().map(|&(code, label)| {
            let active = self.target_lang == code;
            let bg = if active {
                Color::from_rgb8(14, 116, 144)
            } else {
                Color::from_rgb8(34, 41, 56)
            };
            button(text(label).size(10))
                .on_press(Message::SetTargetLang(code.to_string()))
                .padding([2, 6])
                .style(move |_theme, _status| button::Style {
                    background: Some(bg.into()),
                    text_color: Color::WHITE,
                    border: Border {
                        radius: 4.0.into(),
                        ..Border::default()
                    },
                    ..button::Style::default()
                })
                .into()
        });

        let mut head = row![
            text(if self.translation_query.is_empty() {
                s.lbl_translation
            } else {
                self.translation_query.as_str()
            })
            .size(13)
            .color(Color::from_rgb8(251, 191, 36)),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if let Some(res) = &self.translation_result {
            if let Some(ipa) = &res.ipa {
                head = head.push(text(ipa).size(12).color(Color::from_rgb8(56, 189, 248)));
            }
            if let Some(pos) = &res.part_of_speech {
                head = head.push(text(pos).size(11).color(Color::from_rgb8(148, 163, 184)));
            }
        }

        head = head
            .push(space::horizontal())
            .push(row(lang_pills).spacing(3))
            .push(
                button(text("×").size(13))
                    .on_press(Message::ClearTranslation)
                    .padding([1, 6])
                    .style(ghost_btn_style),
            );

        let mut body_col = column![head].spacing(5);

        if self.translation_loading {
            body_col = body_col.push(
                text(s.lbl_translating)
                    .size(14)
                    .color(Color::from_rgb8(148, 163, 184)),
            );
        } else if let Some(res) = &self.translation_result {
            body_col = body_col.push(
                text(&res.translation)
                    .size(16)
                    .color(Color::from_rgb8(52, 211, 153)),
            );
            if !res.alternatives.is_empty() {
                body_col = body_col.push(
                    text(res.alternatives.join(" • "))
                        .size(12)
                        .color(Color::from_rgb8(203, 213, 225)),
                );
            }
            if let Some(def) = &res.definition {
                body_col = body_col.push(text(def).size(11).color(Color::from_rgb8(148, 163, 184)));
            }
        } else if let Some(err) = &self.translation_error {
            body_col = body_col.push(text(err).size(12).color(Color::from_rgb8(248, 113, 113)));
        }

        if let Some((start, end)) = self.selected_word_range {
            let can_left = start > 0;
            let can_right = end + 1 < self.active_tokens.len();
            body_col = body_col.push(
                row![
                    button(text(s.btn_expand_left).size(11))
                        .on_press_maybe(can_left.then_some(Message::ExpandSelectionLeft))
                        .padding([3, 8])
                        .style(ghost_btn_style),
                    button(text(s.btn_expand_right).size(11))
                        .on_press_maybe(can_right.then_some(Message::ExpandSelectionRight))
                        .padding([3, 8])
                        .style(ghost_btn_style),
                    space::horizontal(),
                    button(text(s.btn_translate_phrase).size(11))
                        .on_press(Message::TranslateFullPhrase)
                        .padding([3, 8])
                        .style(ghost_btn_style),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }

        Some(
            container(body_col)
                .width(Length::Fill)
                .padding([8, 10])
                .style(|_theme| container::Style {
                    background: Some(Color::from_rgb8(18, 25, 38).into()),
                    border: Border {
                        radius: 6.0.into(),
                        width: 1.0,
                        color: Color::from_rgb8(217, 119, 6),
                    },
                    ..container::Style::default()
                })
                .into(),
        )
    }

    fn render_active_caption_strip(&self, pos_ms: u64) -> Element<'_, Message> {
        if self.blind_mode == BlindMode::AudioOnly {
            return text("••• Audio Only (B) •••")
                .size(14)
                .color(Color::from_rgb8(148, 163, 184))
                .into();
        }
        if !self.active_tokens.is_empty() {
            return self.render_token_pills(pos_ms);
        }
        let fallback = self
            .segments
            .get(self.active_segment_idx)
            .map_or("—", |seg| seg.text.as_str());
        text(fallback).size(15).into()
    }

    fn render_token_pills(&self, pos_ms: u64) -> Element<'_, Message> {
        if self.blind_mode == BlindMode::AudioOnly {
            return text("••••••••••")
                .size(13)
                .color(Color::from_rgb8(100, 116, 139))
                .into();
        }

        let mut word_pills: Vec<Element<'_, Message>> =
            Vec::with_capacity(self.active_tokens.len() * 2);

        for (tok_idx, tok) in self.active_tokens.iter().enumerate() {
            let spoken = pos_ms >= tok.start_ms && pos_ms <= tok.end_ms;
            let is_masked =
                self.blind_mode == BlindMode::Masked && !self.revealed_words.contains(&tok_idx);
            let is_selected = self
                .selected_word_range
                .is_some_and(|(s, e)| tok_idx >= s && tok_idx <= e);
            let prosody = (self.show_stress && self.blind_mode == BlindMode::Off)
                .then(|| self.deck_data.word_prosody.get(tok_idx))
                .flatten();

            let (stress_size, stress_text_col, stress_bg, stress_border) =
                match prosody.map(|p| p.stress) {
                    Some(StressLevel::Strong) => (
                        16.0_f32,
                        Color::WHITE,
                        Color::from_rgb8(44, 52, 72),
                        Color::from_rgba8(251, 191, 36, 0.72),
                    ),
                    Some(StressLevel::Weak) => (
                        13.0_f32,
                        Color::from_rgb8(148, 163, 184),
                        Color::from_rgb8(26, 32, 45),
                        Color::TRANSPARENT,
                    ),
                    _ => (
                        15.0_f32,
                        Color::WHITE,
                        Color::from_rgb8(38, 45, 61),
                        Color::TRANSPARENT,
                    ),
                };

            let (bg, border_color, border_width) = if is_selected {
                (
                    Color::from_rgb8(146, 64, 14),
                    Color::from_rgb8(251, 191, 36),
                    1.2,
                )
            } else if spoken {
                (
                    Color::from_rgb8(14, 116, 144),
                    Color::from_rgb8(56, 189, 248),
                    0.9,
                )
            } else if is_masked {
                (Color::from_rgb8(45, 53, 72), Color::TRANSPARENT, 0.0)
            } else {
                let bw = if stress_border.a > 0.0 { 1.1 } else { 0.0 };
                (stress_bg, stress_border, bw)
            };

            let mut display = if is_masked {
                "·".repeat(tok.word.chars().count().clamp(3, 8))
            } else {
                tok.word.clone()
            };

            if !is_masked && let Some(p) = prosody {
                let is_prominent_arrow = p.stress == StressLevel::Strong
                    || tok_idx + 1 == self.active_tokens.len()
                    || tok.word.ends_with([',', '?', '!', '.']);
                if is_prominent_arrow {
                    match p.pitch_dir {
                        PitchDirection::Rising => display.push_str(" ↗"),
                        PitchDirection::Falling => display.push_str(" ↘"),
                        PitchDirection::Flat => {}
                    }
                }
            }

            let text_col = if is_masked {
                Color::from_rgb8(148, 163, 184)
            } else if spoken || is_selected {
                Color::WHITE
            } else {
                stress_text_col
            };

            let font_size = if is_masked { 15.0 } else { stress_size };

            word_pills.push(
                button(text(display).size(font_size).color(text_col))
                    .on_press(Message::ClickWord(tok_idx))
                    .padding([2, 6])
                    .style(move |_theme, status| {
                        let hovered_bg = if matches!(status, button::Status::Hovered) {
                            Color {
                                r: (bg.r + 0.07).clamp(0.0, 1.0),
                                g: (bg.g + 0.07).clamp(0.0, 1.0),
                                b: (bg.b + 0.07).clamp(0.0, 1.0),
                                a: bg.a,
                            }
                        } else {
                            bg
                        };
                        button::Style {
                            background: Some(hovered_bg.into()),
                            text_color: text_col,
                            border: Border {
                                radius: 8.0.into(),
                                width: border_width,
                                color: border_color,
                            },
                            ..button::Style::default()
                        }
                    })
                    .into(),
            );

            // Pause separator (`|` short pause, `‖` longer pause) between words when stress layer is on.
            if tok_idx + 1 < self.active_tokens.len()
                && let Some(p) = prosody
            {
                let has_clause_punct = tok.word.ends_with([',', ';', ':', '—', '–']);
                if p.pause_after_ms >= 360 {
                    word_pills.push(
                        text("‖")
                            .size(14)
                            .color(Color::from_rgba8(251, 191, 36, 0.78))
                            .into(),
                    );
                } else if p.pause_after_ms >= 180 || has_clause_punct {
                    word_pills.push(
                        text("|")
                            .size(13)
                            .color(Color::from_rgba8(148, 163, 184, 0.65))
                            .into(),
                    );
                }
            }
        }

        row(word_pills)
            .spacing(5)
            .align_y(Alignment::Center)
            .wrap()
            .into()
    }
}
