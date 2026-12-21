use crate::app::{App, Message, Route};
use crate::theme;
use calibrs_core::model::{Format, PageBackground, ReaderKind, SortBy};
use iced::widget::{
    button, column, container, pick_list, row, scrollable, slider, text, text_input, toggler,
};
use iced::{Alignment, Element, Length};

pub fn card<'a>(title: &'a str, content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(column![text(title).size(17), content.into()].spacing(14))
        .padding(18)
        .width(Length::Fill)
        .style(theme::panel)
        .into()
}

/// One row per library, each leading to its options.
fn libraries(app: &App) -> Element<'_, Message> {
    if app.libraries.is_empty() {
        return button(text("Add a library folder").size(13))
            .on_press(Message::Navigate(Route::AddLibrary))
            .style(theme::secondary)
            .into();
    }
    column(app.libraries.iter().map(|lib| {
        let id = lib.id;
        row![
            button(
                column![
                    text(&lib.name).size(14),
                    text(lib.root_path.display().to_string())
                        .size(12)
                        .color(theme::MUTED),
                ]
                .spacing(2),
            )
            .on_press(Message::Navigate(Route::LibrarySettings(id)))
            .width(Length::Fill)
            .padding([8, 10])
            .style(theme::nav(false)),
            toggler(!lib.hidden)
                .label("Shown")
                .on_toggle(move |shown| Message::SetLibraryHidden(id, !shown)),
        ]
        .spacing(12)
        .align_y(Alignment::Center)
        .into()
    }))
    .spacing(2)
    .into()
}

fn readers(app: &App) -> Element<'_, Message> {
    let mut col = column![
        text("Books open in the built-in reader, or with an external command: `{}` is replaced by the file path, and an empty command uses the system default application.")
            .size(12)
            .color(theme::MUTED)
    ]
    .spacing(10);
    for format in Format::ALL {
        let kind = app.config.reader_kind(*format);
        let mut line = row![
            text(format.label()).width(60),
            pick_list(ReaderKind::ALL, Some(kind), move |k| {
                Message::ReaderKindChanged(*format, k)
            })
            .padding(8),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        if kind == ReaderKind::External {
            let value = app
                .config
                .readers
                .get(format.as_str())
                .map(String::as_str)
                .unwrap_or("");
            line = line.push(
                text_input("system default", value)
                    .on_input(move |v| Message::ReaderChanged(*format, v))
                    .padding(8)
                    .style(theme::input),
            );
        }
        col = col.push(line);
    }
    col.into()
}

pub fn view(app: &App) -> Element<'_, Message> {
    let general = column![
        toggler(app.config.watch)
            .label("Rescan automatically when files change")
            .on_toggle(Message::ToggleWatch),
        row![
            button(text("Rescan all libraries").size(13))
                .on_press(Message::RescanAll)
                .style(theme::secondary),
        ],
        text(format!("Database: {}", app.paths.db.display()))
            .size(12)
            .color(theme::MUTED),
        text(format!("Covers cache: {}", app.paths.covers.display()))
            .size(12)
            .color(theme::MUTED),
    ]
    .spacing(12);

    let formats = column![
        text("Flag books in older or read-only formats on their cover and offer to migrate them to a format whose metadata we can write.")
            .size(12)
            .color(theme::MUTED),
        toggler(app.config.propose_epub3)
            .label("Propose EPUB 3 migration (flag EPUB 2 books on their cover)")
            .on_toggle(Message::ToggleProposeEpub3),
        toggler(app.config.propose_cbz)
            .label("Propose CBZ migration (flag CBR books on their cover)")
            .on_toggle(Message::ToggleProposeCbz),
    ]
    .spacing(12);

    let ui = column![
        row![
            text("Cover size").size(13).width(120),
            slider(
                110.0..=260.0,
                app.config.card_width,
                Message::CardWidthChanged,
            )
            .on_release(Message::CardWidthReleased)
            .width(240),
            text(format!("{:.0} px", app.config.card_width))
                .size(12)
                .color(theme::MUTED),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
        row![
            text("Sort by").size(13).width(120),
            pick_list(SortBy::ALL, Some(app.config.sort), Message::SortChanged).text_size(13),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
        row![
            text("Page background").size(13).width(120),
            pick_list(
                PageBackground::ALL,
                Some(app.config.page_background),
                Message::PageBackgroundChanged,
            )
            .text_size(13),
            text("Pages of the book behind its details and the hovered cover")
                .size(12)
                .color(theme::MUTED),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    ]
    .spacing(12);

    let kobo = column![
        toggler(app.config.kobo_sync_progress)
            .label("Sync reading progress")
            .on_toggle(Message::ToggleKoboSync),
        text("When a Kobo is connected, import its read status and reading positions into the library. Statuses only move forward, and a position is taken when the book was read on the Kobo more recently than here. The Kobo itself is never modified.")
            .size(12)
            .color(theme::MUTED),
        toggler(app.config.kobo_sync_series)
            .label("Sync series")
            .on_toggle(Message::ToggleKoboSeries),
        text("The Kobo ignores the series stored in books copied onto it. When a Kobo is connected, write the series read from its books into the Kobo's database (.kobo/KoboReader.sqlite), as calibre does. This updates the Kobo's database. Books sent during a connection get their series on the next one, once the Kobo has imported them.")
            .size(12)
            .color(theme::MUTED),
    ]
    .spacing(12);

    // The column is capped in width: center it in the window.
    scrollable(
        container(
            column![
                card("General", general),
                card("UI", ui),
                card("Reader", readers(app)),
                card("Ebooks format", formats),
                card("Kobo", kobo),
                card("Libraries", libraries(app)),
            ]
            .spacing(16)
            .padding([0, 20])
            .max_width(900),
        )
        .center_x(Length::Fill),
    )
    .height(Length::Fill)
    .into()
}
