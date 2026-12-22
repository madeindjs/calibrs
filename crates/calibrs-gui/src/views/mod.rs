//! View functions: each renders a part of the window from `&App`.

pub mod about;
pub mod backdrop;
pub mod book_detail;
pub mod book_fx;
pub mod fan;
pub mod grid;
pub mod libraries;
pub mod reader;
pub mod send_dialog;
pub mod series_detail;
pub mod settings;
pub mod table;
pub mod toolbar;

use crate::app::{App, Message, Route};
use crate::theme;
use iced::widget::{Space, button, column, container, row, stack, text};
use iced::{Alignment, Element, Length, Padding};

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

    let body = column![
        toolbar::view(app),
        container(transition(app, content)).height(Length::Fill),
        activity_bar(app),
    ]
    .height(Length::Fill);
    let body: Element<'_, Message> = match &app.send_dialog {
        Some(dialog) => send_dialog::overlay(dialog, body.into()),
        None if matches!(app.route, Route::Table(_)) => table::fill_overlay(app, body.into()),
        None => body.into(),
    };
    match &app.status {
        // The reader shows it in its own bar: the webview would cover the toast.
        Some(_) if matches!(app.route, Route::Reader(_)) => body,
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
            .padding(Padding {
                bottom: 16.0 + activity_bar_height(app),
                ..Padding::new(16.0)
            }),
        ]
        .into(),
        None => body,
    }
}

/// One background job shown in the activity bar.
struct Activity {
    label: String,
    /// `None` while the amount of work is not known yet.
    fraction: Option<f32>,
}

/// What runs in the background (scans, imports, saves), each with a progress
/// line, at the bottom of the window. Empty when nothing runs.
fn activity_bar(app: &App) -> Element<'_, Message> {
    let jobs = activities(app);
    if jobs.is_empty() {
        return Space::new().height(0).into();
    }
    let lines = jobs.into_iter().map(|job| {
        let share = job.fraction.unwrap_or(0.0).clamp(0.0, 1.0);
        let filled = (share * 1000.0).round() as u16;
        let mut bar = row![].height(3);
        if filled > 0 {
            bar = bar.push(
                container(Space::new())
                    .width(Length::FillPortion(filled))
                    .height(3)
                    .style(theme::progress_fill),
            );
        }
        if filled < 1000 {
            bar = bar.push(
                container(Space::new())
                    .width(Length::FillPortion(1000 - filled))
                    .height(3)
                    .style(theme::progress_track),
            );
        }
        let percent = job
            .fraction
            .map(|f| format!("{:.0}%", f.clamp(0.0, 1.0) * 100.0))
            .unwrap_or_default();
        column![
            row![
                text(job.label).size(12),
                Space::new().width(Length::Fill),
                text(percent).size(12).color(theme::MUTED),
            ]
            .spacing(12),
            bar,
        ]
        .spacing(4)
        .into()
    });
    container(column(lines).spacing(8))
        .width(Length::Fill)
        .padding([8, 16])
        .style(theme::activity_bar)
        .into()
}

/// Background jobs to show; none in the reader, whose native webview would
/// cover the bar.
fn activities(app: &App) -> Vec<Activity> {
    if matches!(app.route, Route::Reader(_)) {
        return Vec::new();
    }
    let mut jobs: Vec<Activity> = app
        .libraries
        .iter()
        .filter_map(|lib| {
            let p = app.scanning.get(&lib.id)?;
            Some(Activity {
                label: format!("{} — {}", lib.name, p.label()),
                fraction: p.fraction(),
            })
        })
        .collect();
    if let Some((done, total)) = app.saving {
        jobs.push(Activity {
            label: format!("Saving metadata {done}/{total}"),
            fraction: (total > 0).then(|| done as f32 / total as f32),
        });
    }
    jobs
}

/// Height of one line of the activity bar, to keep the status toast above it.
const ACTIVITY_LINE: f32 = 30.0;

fn activity_bar_height(app: &App) -> f32 {
    match activities(app).len() {
        0 => 0.0,
        n => 16.0 + n as f32 * ACTIVITY_LINE,
    }
}

/// Slide a screen without cards up and fade it in (card screens reveal card by card).
fn transition<'a>(app: &App, content: Element<'a, Message>) -> Element<'a, Message> {
    let cards =
        app.showing_results() || app.route.is_grid() || matches!(app.route, Route::SeriesDetail(_));
    // Sliding the native webview would make it jitter.
    let native = matches!(app.route, Route::Reader(_));
    if cards || native || app.anim_elapsed >= crate::app::PAGE_FADE {
        return content;
    }
    let eased = 1.0 - (1.0 - app.anim_elapsed / crate::app::PAGE_FADE).powi(3);
    stack![
        container(content)
            .padding(Padding {
                top: (1.0 - eased) * 32.0,
                ..Padding::ZERO
            })
            .width(Length::Fill)
            .height(Length::Fill),
        container(Space::new())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(theme::fade(1.0 - eased)),
    ]
    .into()
}

fn main_content(app: &App) -> Element<'_, Message> {
    match &app.route {
        Route::Device(_) if app.cards.is_empty() => device_empty_state(app),
        _ if app.cards.is_empty() && (app.showing_results() || app.route.is_grid()) => {
            empty_state(app)
        }
        _ if app.showing_results() => hover_backdrop(
            app,
            grid::view(
                &app.cards,
                app.config.card_width,
                app.scroll_y,
                app.anim_elapsed,
            ),
        ),
        Route::Home | Route::Kind(_) | Route::Device(_) | Route::Libraries => hover_backdrop(
            app,
            grid::view(
                &app.cards,
                app.config.card_width,
                app.scroll_y,
                app.anim_elapsed,
            ),
        ),
        Route::Table(_) => table::view(app),
        Route::SeriesDetail(_) => hover_backdrop(app, series_detail::view(app)),
        Route::BookDetail(_) => book_detail::view(app),
        Route::Settings => settings::view(app),
        Route::About => about::view(app),
        Route::AddLibrary => libraries::add_page(app),
        Route::LibrarySettings(id) => libraries::settings_view(app, *id),
        Route::Reader(_) => reader::view(app),
    }
}

/// Pages of the hovered book drifting behind a screen of cards.
fn hover_backdrop<'a>(app: &'a App, content: Element<'a, Message>) -> Element<'a, Message> {
    let pages = app
        .hover_backdrop
        .as_deref()
        .map_or(&[][..], |p| app.backdrop_pages(p));
    let visible = app.hovered.is_some() && app.hovered == app.hover_backdrop;
    stack![
        backdrop::backdrop(pages)
            .visible(visible)
            .scrolling(app.scrolling_pages()),
        content
    ]
    .into()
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
                .on_press(Message::Navigate(Route::AddLibrary))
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
