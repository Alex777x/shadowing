mod app;
mod canvas_deck;
mod coaching;
mod demo;
mod icon;
mod jobs;
mod style;
mod views;

use app::ShadowingApp;
use tracing_subscriber::EnvFilter;

fn main() -> iced::Result {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .try_init();

    iced::application(ShadowingApp::boot, ShadowingApp::update, ShadowingApp::view)
        .title(ShadowingApp::title)
        .theme(ShadowingApp::theme)
        .subscription(ShadowingApp::subscription)
        .window(iced::window::Settings {
            size: iced::Size::new(1340.0, 860.0),
            position: iced::window::Position::Centered,
            icon: icon::window_icon(),
            ..iced::window::Settings::default()
        })
        .run()
}
