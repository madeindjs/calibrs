mod app;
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

    iced::application(App::new, App::update, views::view)
        .title(App::title)
        .theme(|_: &App| theme::theme())
        .subscription(App::subscription)
        .window_size((1280.0, 820.0))
        .centered()
        .run()
}
