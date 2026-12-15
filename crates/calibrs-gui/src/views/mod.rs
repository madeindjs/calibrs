//! View functions: each renders a part of the window from `&App`.

pub mod book_detail;
pub mod book_fx;
pub mod grid;
pub mod series_detail;
pub mod settings;
pub mod sidebar;
pub mod table;
pub mod toolbar;

use crate::app::{App, Message, Route};
use crate::theme;
use iced::widget::{Space, button, column, container, row, scrollable, stack, text};
use iced::{Alignment, Element, Length};

pub fn view(app: &App) -> Element<'_, Message> {
    let content: Element<'_, Message> = match &app.db {
        Err(e) => container(
            column![
                text("Cannot open the library database").size(22),
                text(e).color(theme::DANGER)
            ]
            .spacing(10),
        )
        .center(Length::Fill)
        .into(),
        Ok(_) => main_content(app),
    };

    let mut main = column![toolbar::view(app), content].height(Length::Fill);
    if app.route == Route::Settings {
        main = column![content_header(app), settings::view(app)].height(Length::Fill);
    }

    let body = row![sidebar::view(app), main.width(Length::Fill)];
    match &app.status {
        Some(status) => stack![
            body,
            container(
                container(
                    row![
                        text(status).size(13),
                        button(text("✕").size(12))
                            .on_press(Message::DismissStatus)
                            .style(theme::secondary)
                            .padding([2, 8]),
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center),
                )
                .padding([8, 14])
                .style(theme::status_bar),
            )
            .align_bottom(Length::Fill)
            .align_right(Length::Fill)
            .padding(16),
        ]
        .into(),
        None => body.into(),
    }
}

fn content_header(_app: &App) -> Element<'_, Message> {
    container(text("Settings").size(22))
        .padding([16, 20])
        .into()
}

fn main_content(app: &App) -> Element<'_, Message> {
    match &app.route {
        Route::Device(_) if app.cards.is_empty() => device_empty_state(app),
        Route::Series(_) | Route::Books { .. } if app.cards.is_empty() => empty_state(app),
        Route::Series(_) | Route::Books { .. } | Route::Device(_) => {
            grid::view(&app.cards, app.config.card_width, app.scroll_y)
        }
        Route::Table(_) => table::view(app),
        Route::Authors(_) => authors(app),
        Route::SeriesDetail(_) => series_detail::view(app),
        Route::BookDetail(_) => book_detail::view(app),
        Route::Settings => Space::new().into(),
    }
}

fn device_empty_state(app: &App) -> Element<'_, Message> {
    let loaded = matches!(&app.route, Route::Device(m) if app.device_books.contains_key(m));
    let title = if !loaded {
        "Reading the device…"
    } else if !app.search.trim().is_empty() {
        "Nothing matches your search"
    } else {
        "No book on this device"
    };
    container(text(title).size(22)).center(Length::Fill).into()
}

fn empty_state(app: &App) -> Element<'_, Message> {
    let (title, hint): (&str, Element<'_, Message>) = if app.libraries.is_empty() {
        (
            "Your bookshelf is empty",
            button(text("Add a library folder"))
                .on_press(Message::Navigate(Route::Settings))
                .padding([10, 18])
                .style(theme::primary)
                .into(),
        )
    } else if !app.search.trim().is_empty() {
        (
            "Nothing matches your search",
            text("Try other words.").color(theme::MUTED).into(),
        )
    } else if !app.scanning.is_empty() {
        (
            "Scanning your files…",
            text("Covers will appear in a moment.")
                .color(theme::MUTED)
                .into(),
        )
    } else {
        (
            "Nothing here yet",
            text("Add files to your library folder, they will show up automatically.")
                .color(theme::MUTED)
                .into(),
        )
    };
    container(
        column![text(title).size(22), hint]
            .spacing(14)
            .align_x(Alignment::Center),
    )
    .center(Length::Fill)
    .into()
}

fn authors(app: &App) -> Element<'_, Message> {
    let scope = app.route.scope();
    let items = app.authors.iter().map(|(name, count)| {
        button(
            row![
                text(name).width(Length::Fill),
                text(count.to_string()).color(theme::MUTED)
            ]
            .align_y(Alignment::Center),
        )
        .on_press(Message::Navigate(Route::Books {
            scope,
            author: Some(name.clone()),
        }))
        .padding([10, 14])
        .width(Length::Fill)
        .style(theme::card)
        .into()
    });
    scrollable(
        container(column(items).spacing(2).max_width(700))
            .padding(20)
            .width(Length::Fill),
    )
    .height(Length::Fill)
    .into()
}

/// Human readable file size.
pub fn file_size(bytes: i64) -> String {
    let b = bytes as f64;
    match b {
        b if b >= 1e9 => format!("{:.1} GB", b / 1e9),
        b if b >= 1e6 => format!("{:.1} MB", b / 1e6),
        b if b >= 1e3 => format!("{:.0} KB", b / 1e3),
        _ => format!("{bytes} B"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn file_sizes() {
        assert_eq!(super::file_size(512), "512 B");
        assert_eq!(super::file_size(2_500_000), "2.5 MB");
    }
}
