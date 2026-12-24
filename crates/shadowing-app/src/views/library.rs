use std::sync::atomic::Ordering;

use iced::widget::{button, column, container, image, row, scrollable, text, text_input};
use iced::{Alignment, Border, Color, ContentFit, Element, Length};
use shadowing_core::SourceType;
use shadowing_media::YoutubeQuality;

use crate::app::{ActiveJobKind, Message, ShadowingApp};
use crate::style::{
    danger_btn_style, format_human_duration, ghost_btn_style, loading_bar, panel_style,
    primary_btn_style, selectable_btn, step_progress_card,
};

impl ShadowingApp {
    pub(crate) fn view_library(&self) -> Element<'_, Message> {
        let s = self.ui_lang.strings();

        let import_bar = row![
            text_input(s.youtube_placeholder, &self.youtube_url)
                .on_input(Message::YoutubeUrlChanged)
                .on_submit(Message::ImportYoutubeClicked)
                .padding(10)
                .width(Length::Fill),
            button(text(s.btn_import_youtube))
                .on_press_maybe((!self.busy).then_some(Message::ImportYoutubeClicked))
                .padding([10, 14])
                .style(primary_btn_style),
            button(text(s.btn_open_local))
                .on_press_maybe((!self.busy).then_some(Message::ImportLocalClicked))
                .padding([10, 14])
                .style(ghost_btn_style),
            button(text(s.btn_create_demo))
                .on_press(Message::CreateDemoClicked)
                .padding([10, 14])
                .style(ghost_btn_style),
        ]
        .spacing(10)
        .align_y(Alignment::Center);

        let quality_buttons = YoutubeQuality::ALL.iter().map(|&q| {
            let label = match q {
                YoutubeQuality::AudioOnly => s.yt_quality_audio.to_string(),
                other => other.as_setting().to_string(),
            };
            selectable_btn(label, self.yt_quality == q, Message::SetYoutubeQuality(q))
        });
        let quality_row = row![
            text(s.lbl_yt_quality)
                .size(12)
                .color(Color::from_rgb8(148, 163, 184)),
            row(quality_buttons).spacing(6),
        ]
        .spacing(10)
        .align_y(Alignment::Center);

        let list_content: Element<'_, Message> = if self.media_items.is_empty() {
            container(text(s.empty_library).size(15))
                .padding(24)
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
                                .height(63)
                                .content_fit(ContentFit::Cover),
                        )
                        .width(112)
                        .height(63)
                        .style(|_theme| container::Style {
                            background: Some(Color::from_rgb8(12, 16, 24).into()),
                            border: Border {
                                radius: 6.0.into(),
                                width: 1.0,
                                color: Color::from_rgb8(51, 65, 85),
                            },
                            ..container::Style::default()
                        })
                        .into()
                    } else if !item.has_video {
                        container(
                            text("♪ Audio")
                                .size(12)
                                .color(Color::from_rgb8(125, 211, 252)),
                        )
                        .width(112)
                        .height(63)
                        .center_x(Length::Fill)
                        .center_y(Length::Fill)
                        .style(|_theme| container::Style {
                            background: Some(Color::from_rgb8(17, 29, 44).into()),
                            border: Border {
                                radius: 6.0.into(),
                                width: 1.0,
                                color: Color::from_rgb8(40, 74, 102),
                            },
                            ..container::Style::default()
                        })
                        .into()
                    } else {
                        container(text("▶").size(18).color(Color::from_rgb8(100, 116, 139)))
                            .width(112)
                            .height(63)
                            .center_x(Length::Fill)
                            .center_y(Length::Fill)
                            .style(|_theme| container::Style {
                                background: Some(Color::from_rgb8(15, 20, 30).into()),
                                border: Border {
                                    radius: 6.0.into(),
                                    width: 1.0,
                                    color: Color::from_rgb8(45, 55, 72),
                                },
                                ..container::Style::default()
                            })
                            .into()
                    };

                container(
                    row![
                        preview,
                        column![
                            text(&item.title).size(16),
                            text(format!(
                                "{badge}  •  {dur}  •  {seg_count} {}  •  {}",
                                s.lbl_phrases, item.language
                            ))
                            .size(12)
                            .color(Color::from_rgb8(148, 163, 184)),
                        ]
                        .spacing(5)
                        .width(Length::Fill),
                        button(text(s.btn_open_studio).size(13))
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
                            .style(danger_btn_style),
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center),
                )
                .padding(10)
                .style(panel_style(Color::from_rgb8(28, 33, 45)))
                .into()
            });

            scrollable(column(cards).spacing(10))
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
                        .color(Color::from_rgb8(251, 191, 36)),
                        loading_bar(self.spinner_phase, Color::from_rgb8(245, 158, 11)),
                    ]
                    .spacing(6),
                )
                .padding([10, 14])
                .width(Length::Fill)
                .style(panel_style(Color::from_rgb8(28, 33, 45)))
                .into(),
            };
            content = content.push(stepper);
        }
        content.push(list_content).into()
    }
}
