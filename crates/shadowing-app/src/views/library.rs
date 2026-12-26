use std::sync::atomic::Ordering;

use iced::widget::{button, column, container, image, row, scrollable, text, text_input};
use iced::{Alignment, Border, ContentFit, Element, Length};
use shadowing_core::SourceType;
use shadowing_media::YoutubeQuality;

use crate::app::{ActiveJobKind, Message, ShadowingApp};
use crate::style::{
    BG_DEEP, BG_SURFACE, FONT_MEDIUM, FONT_MONO, HAIRLINE, RADIUS_CONTROL, TEXT_MUTED,
    TEXT_PRIMARY, TEXT_SECONDARY, card_style, format_human_duration, ghost_btn_style, loading_bar,
    primary_btn_style, selectable_btn, step_progress_card, subtle_danger_btn_style,
    text_input_style,
};

impl ShadowingApp {
    pub(crate) fn view_library(&self) -> Element<'_, Message> {
        let s = self.ui_lang.strings();

        let import_bar = row![
            text_input(s.youtube_placeholder, &self.youtube_url)
                .on_input(Message::YoutubeUrlChanged)
                .on_submit(Message::ImportYoutubeClicked)
                .padding([8, 12])
                .size(13)
                .style(text_input_style)
                .width(Length::Fill),
            button(text(s.btn_import_youtube).size(13).font(FONT_MEDIUM))
                .on_press_maybe((!self.busy).then_some(Message::ImportYoutubeClicked))
                .padding([8, 16])
                .style(primary_btn_style),
            button(text(s.btn_open_local).size(13))
                .on_press_maybe((!self.busy).then_some(Message::ImportLocalClicked))
                .padding([8, 12])
                .style(ghost_btn_style),
            button(text(s.btn_create_demo).size(13))
                .on_press(Message::CreateDemoClicked)
                .padding([8, 12])
                .style(ghost_btn_style),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let quality_buttons = YoutubeQuality::ALL.iter().map(|&q| {
            let label = match q {
                YoutubeQuality::AudioOnly => s.yt_quality_audio.to_string(),
                other => other.as_setting().to_string(),
            };
            selectable_btn(label, self.yt_quality == q, Message::SetYoutubeQuality(q))
        });
        let quality_row = row![
            text(s.lbl_yt_quality).size(12).color(TEXT_MUTED),
            row(quality_buttons).spacing(4),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let list_content: Element<'_, Message> = if self.media_items.is_empty() {
            container(text(s.empty_library).size(14).color(TEXT_SECONDARY))
                .padding(32)
                .center_x(Length::Fill)
                .into()
        } else {
            let cards = self.media_items.iter().map(|(item, seg_count)| {
                let badge = match item.source_type {
                    SourceType::YouTube => "YouTube",
                    SourceType::Local => "Local",
                };
                let dur = format_human_duration(item.duration_ms, self.ui_lang);
                let media_id_open = item.id.clone();
                let media_id_sub = item.id.clone();
                let media_id_del = item.id.clone();

                let preview: Element<'_, Message> =
                    if let Some(handle) = self.library_thumbs.get(&item.id) {
                        container(
                            image(handle.clone())
                                .width(112)
                                .height(64)
                                .content_fit(ContentFit::Cover),
                        )
                        .width(112)
                        .height(64)
                        .style(|_theme| container::Style {
                            background: Some(BG_DEEP.into()),
                            border: Border {
                                radius: RADIUS_CONTROL.into(),
                                width: 1.0,
                                color: HAIRLINE,
                            },
                            ..container::Style::default()
                        })
                        .into()
                    } else if !item.has_video {
                        container(text(s.lbl_audio_only_badge).size(11).color(TEXT_MUTED))
                            .width(112)
                            .height(64)
                            .center_x(Length::Fill)
                            .center_y(Length::Fill)
                            .style(|_theme| container::Style {
                                background: Some(BG_DEEP.into()),
                                border: Border {
                                    radius: RADIUS_CONTROL.into(),
                                    width: 1.0,
                                    color: HAIRLINE,
                                },
                                ..container::Style::default()
                            })
                            .into()
                    } else {
                        container(text("VID").size(11).font(FONT_MONO).color(TEXT_MUTED))
                            .width(112)
                            .height(64)
                            .center_x(Length::Fill)
                            .center_y(Length::Fill)
                            .style(|_theme| container::Style {
                                background: Some(BG_DEEP.into()),
                                border: Border {
                                    radius: RADIUS_CONTROL.into(),
                                    width: 1.0,
                                    color: HAIRLINE,
                                },
                                ..container::Style::default()
                            })
                            .into()
                    };

                container(
                    row![
                        preview,
                        column![
                            text(&item.title)
                                .size(15)
                                .font(FONT_MEDIUM)
                                .color(TEXT_PRIMARY),
                            text(format!(
                                "{badge} · {dur} · {seg_count} {} · {}",
                                s.lbl_phrases, item.language
                            ))
                            .size(12)
                            .font(FONT_MONO)
                            .color(TEXT_MUTED),
                        ]
                        .spacing(4)
                        .width(Length::Fill),
                        button(text(s.btn_open_studio).size(13).font(FONT_MEDIUM))
                            .on_press(Message::OpenMedia(media_id_open))
                            .padding([8, 12])
                            .style(primary_btn_style),
                        button(text(s.btn_import_subs).size(13))
                            .on_press(Message::ImportSubtitlesClicked(media_id_sub))
                            .padding([8, 12])
                            .style(ghost_btn_style),
                        button(text(s.btn_delete).size(13))
                            .on_press(Message::DeleteMedia(media_id_del))
                            .padding([8, 12])
                            .style(subtle_danger_btn_style),
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center),
                )
                .padding(12)
                .style(card_style(BG_SURFACE))
                .into()
            });

            scrollable(column(cards).spacing(8))
                .height(Length::Fill)
                .into()
        };

        let mut content = column![import_bar, quality_row].spacing(12);
        if self.busy {
            let stage = usize::from(self.job_stage.load(Ordering::Relaxed));
            let stepper: Element<'_, Message> = match self.active_job_kind {
                Some(ActiveJobKind::YoutubeImport) => step_progress_card(
                    &[s.step_yt_download, s.step_audio_norm, s.step_subtitles],
                    stage,
                    self.spinner_phase,
                ),
                Some(ActiveJobKind::LocalImport) => step_progress_card(
                    &[s.step_audio_norm, s.step_preview],
                    stage,
                    self.spinner_phase,
                ),
                _ => container(
                    column![
                        text(if self.status_line.is_empty() {
                            s.lbl_working
                        } else {
                            self.status_line.as_str()
                        })
                        .size(13)
                        .color(TEXT_SECONDARY),
                        loading_bar(self.spinner_phase, crate::style::ACCENT),
                    ]
                    .spacing(8),
                )
                .padding([12, 16])
                .width(Length::Fill)
                .style(card_style(BG_SURFACE))
                .into(),
            };
            content = content.push(stepper);
        }
        content.push(list_content).into()
    }
}
