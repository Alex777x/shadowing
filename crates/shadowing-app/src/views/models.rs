use iced::widget::{button, column, container, row, scrollable, text};
use iced::{Alignment, Element, Length};
use shadowing_stt::WhisperModelKind;

use crate::app::{Message, ShadowingApp};
use crate::style::{
    ACCENT, BG_SURFACE, FONT_MEDIUM, FONT_MONO, SEMANTIC_DANGER, SEMANTIC_OK, TEXT_MUTED,
    TEXT_PRIMARY, TEXT_SECONDARY, card_style, primary_btn_style, status_dot,
};

impl ShadowingApp {
    pub(crate) fn view_models(&self) -> Element<'_, Message> {
        let s = self.ui_lang.strings();

        let model_rows = WhisperModelKind::ALL.iter().map(|&kind| {
            let installed = self.installed_models.contains(&kind);
            let is_downloading = self.downloading_model == Some(kind);

            let action: Element<'_, Message> = if installed {
                row![
                    status_dot(SEMANTIC_OK),
                    text(s.model_installed).size(12).color(SEMANTIC_OK),
                ]
                .spacing(6)
                .align_y(Alignment::Center)
                .into()
            } else if is_downloading {
                text(s.lbl_downloading).size(12).color(ACCENT).into()
            } else {
                button(text(s.btn_download_model).size(13).font(FONT_MEDIUM))
                    .on_press_maybe(
                        self.downloading_model
                            .is_none()
                            .then_some(Message::DownloadModelClicked(kind)),
                    )
                    .padding([8, 12])
                    .style(primary_btn_style)
                    .into()
            };

            container(
                row![
                    column![
                        text(kind.display_name())
                            .size(14)
                            .font(FONT_MEDIUM)
                            .color(TEXT_PRIMARY),
                        text(kind.filename())
                            .size(12)
                            .font(FONT_MONO)
                            .color(TEXT_MUTED),
                    ]
                    .spacing(4)
                    .width(Length::Fill),
                    action,
                ]
                .align_y(Alignment::Center),
            )
            .padding([12, 16])
            .style(card_style(BG_SURFACE))
            .into()
        });

        let out_dev = self
            .devices_info
            .default_output
            .as_deref()
            .unwrap_or(s.lbl_none_detected);
        let in_dev = self
            .devices_info
            .default_input
            .as_deref()
            .unwrap_or(s.lbl_none_detected);

        let tool_badge = |name: &'static str, ok: bool| -> Element<'_, Message> {
            let (dot_col, state_label, state_col) = if ok {
                (SEMANTIC_OK, "OK", TEXT_SECONDARY)
            } else {
                (SEMANTIC_DANGER, s.lbl_tool_missing, SEMANTIC_DANGER)
            };
            row![
                status_dot(dot_col),
                text(name).size(12).font(FONT_MONO).color(TEXT_PRIMARY),
                text(state_label).size(12).color(state_col),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .into()
        };

        let audio_card = container(
            column![
                kv_row(
                    s.lbl_output_device,
                    text(out_dev).size(13).color(TEXT_PRIMARY).into(),
                ),
                kv_row(
                    s.lbl_input_device,
                    text(in_dev).size(13).color(TEXT_PRIMARY).into(),
                ),
                kv_row(
                    s.lbl_system_tools,
                    row![
                        tool_badge("ffmpeg", self.cli_tools.ffmpeg),
                        tool_badge("ffprobe", self.cli_tools.ffprobe),
                        tool_badge("yt-dlp", self.cli_tools.yt_dlp),
                    ]
                    .spacing(16)
                    .align_y(Alignment::Center)
                    .into(),
                ),
                kv_row(
                    s.lbl_data_folder,
                    text(self.paths.root().display().to_string())
                        .size(12)
                        .font(FONT_MONO)
                        .color(TEXT_MUTED)
                        .into(),
                ),
            ]
            .spacing(12),
        )
        .padding(16)
        .width(Length::Fill)
        .style(card_style(BG_SURFACE));

        let sheet = column![
            column![
                text(s.settings_models_title)
                    .size(16)
                    .font(FONT_MEDIUM)
                    .color(TEXT_PRIMARY),
                column(model_rows).spacing(8),
            ]
            .spacing(12),
            column![
                text(s.settings_audio_title)
                    .size(16)
                    .font(FONT_MEDIUM)
                    .color(TEXT_PRIMARY),
                audio_card,
            ]
            .spacing(12),
        ]
        .spacing(24)
        .max_width(820)
        .width(Length::Fill);

        scrollable(
            container(sheet)
                .width(Length::Fill)
                .padding([8, 0])
                .center_x(Length::Fill),
        )
        .height(Length::Fill)
        .into()
    }
}

fn kv_row<'a>(label: &'static str, value: Element<'a, Message>) -> Element<'a, Message> {
    row![
        container(text(label).size(13).color(TEXT_MUTED)).width(Length::Fixed(164.0)),
        value,
    ]
    .spacing(12)
    .align_y(Alignment::Center)
    .into()
}
