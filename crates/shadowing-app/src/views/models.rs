use iced::widget::{button, column, container, row, text};
use iced::{Alignment, Color, Element, Length};
use shadowing_stt::WhisperModelKind;

use crate::app::{Message, ShadowingApp};
use crate::style::{panel_style, pill_style};

impl ShadowingApp {
    pub(crate) fn view_models(&self) -> Element<'_, Message> {
        let s = self.ui_lang.strings();

        let model_rows = WhisperModelKind::ALL.iter().map(|&kind| {
            let installed = self.installed_models.contains(&kind);
            let is_downloading = self.downloading_model == Some(kind);

            let action: Element<'_, Message> = if installed {
                container(text(s.model_installed).size(13))
                    .padding([6, 12])
                    .style(pill_style(Color::from_rgb8(20, 83, 45)))
                    .into()
            } else if is_downloading {
                text(s.lbl_downloading).size(13).into()
            } else {
                button(text(s.btn_download_model).size(13))
                    .on_press_maybe(
                        self.downloading_model
                            .is_none()
                            .then_some(Message::DownloadModelClicked(kind)),
                    )
                    .padding([6, 12])
                    .into()
            };

            container(
                row![
                    column![
                        text(kind.display_name()).size(15),
                        text(kind.filename()).size(12),
                    ]
                    .spacing(3)
                    .width(Length::Fill),
                    action,
                ]
                .align_y(Alignment::Center),
            )
            .padding(12)
            .style(panel_style(Color::from_rgb8(28, 33, 45)))
            .into()
        });

        let tools_summary = format!(
            "ffmpeg: {}   |   ffprobe: {}   |   yt-dlp: {}",
            if self.cli_tools.ffmpeg {
                "OK"
            } else {
                "Missing"
            },
            if self.cli_tools.ffprobe {
                "OK"
            } else {
                "Missing"
            },
            if self.cli_tools.yt_dlp {
                "OK"
            } else {
                "Missing"
            },
        );

        let out_dev = self
            .devices_info
            .default_output
            .as_deref()
            .unwrap_or("None detected");
        let in_dev = self
            .devices_info
            .default_input
            .as_deref()
            .unwrap_or("None detected");

        column![
            text(s.settings_models_title).size(18),
            column(model_rows).spacing(8),
            text(s.settings_audio_title).size(18),
            container(
                column![
                    text(format!("Output device: {out_dev}")).size(14),
                    text(format!("Input microphone: {in_dev}")).size(14),
                    text(tools_summary).size(14),
                    text(format!("Data folder: {}", self.paths.root().display())).size(12),
                ]
                .spacing(6),
            )
            .padding(14)
            .width(Length::Fill)
            .style(panel_style(Color::from_rgb8(28, 33, 45))),
        ]
        .spacing(12)
        .into()
    }
}
