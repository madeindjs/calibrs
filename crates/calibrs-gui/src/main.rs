mod app;
mod app_menu;
mod desktop;
mod dock;
mod reader;
mod table;
mod theme;
mod views;

use app::App;
use tracing_subscriber::EnvFilter;

fn main() -> iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("calibrs=info,calibrs_core=info,warn")),
        )
        .init();
    desktop::register();

    iced::application(App::new, App::update, views::view)
        .title(App::title)
        .theme(|_: &App| theme::theme())
        .subscription(App::subscription)
        .window(iced::window::Settings {
            size: iced::Size::new(1280.0, 820.0),
            icon: iced::window::icon::from_file_data(
                include_bytes!("../../../assets/logo.png"),
                None,
            )
            .ok(),
            #[cfg(target_os = "linux")]
            platform_specific: iced::window::settings::PlatformSpecific {
                application_id: desktop::APP_ID.to_owned(),
                ..Default::default()
            },
            ..Default::default()
        })
        .centered()
        .run()
}
