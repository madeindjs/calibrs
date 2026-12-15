use crate::app::{App, Message};
use crate::theme;
use calibrs_core::model::{EpubReader, Format, LibraryKind, PageBackground, SortBy};
use iced::widget::{
    Space, button, column, container, pick_list, row, scrollable, slider, text, text_input, toggler,
};
use iced::{Alignment, Element, Length};

fn card<'a>(title: &'a str, content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(column![text(title).size(17), content.into()].spacing(14))
        .padding(18)
        .width(Length::Fill)
        .style(theme::panel)
        .into()
}

fn libraries(app: &App) -> Element<'_, Message> {
    let mut list = column![].spacing(8);
    for lib in &app.libraries {
        let scanning = app.scanning.get(&lib.id);
        let status = match (scanning, lib.root_path.is_dir()) {
            (Some(p), _) => format!("scanning {}/{}", p.done, p.total),
            (None, false) => "folder not found".into(),
            (None, true) => lib.kind.label().to_owned(),
        };
        let remove: Element<'_, Message> = if app.confirm_remove == Some(lib.id) {
            row![
                button(text("Confirm removal").size(13))
                    .on_press(Message::RemoveLibrary(lib.id))
                    .style(theme::danger),
                button(text("Cancel").size(13))
                    .on_press(Message::ConfirmRemove(None))
                    .style(theme::secondary),
            ]
            .spacing(6)
            .into()
        } else {
            button(text("Remove").size(13))
                .on_press(Message::ConfirmRemove(Some(lib.id)))
                .style(theme::danger)
                .into()
        };
        let lib_id = lib.id;
        let organize = column![
            row![
                text_input(
                    "Organize files, e.g. {series}/{authors} - {title} ({published}) [{language}]",
                    lib.organize_format.as_deref().unwrap_or(""),
                )
                .on_input(move |v| Message::LibraryFormatChanged(lib_id, v))
                .size(13)
                .padding(6)
                .style(theme::input),
                button(text("Organize now").size(13))
                    .on_press_maybe(
                        (lib.organize_format.is_some() && !app.upgrading)
                            .then_some(Message::OrganizeLibrary(lib_id))
                    )
                    .style(theme::secondary),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            text("Files move when you save metadata. Click a tag to add it:")
                .size(11)
                .color(theme::MUTED),
            row(calibrs_core::organize::PLACEHOLDERS.iter().map(|tag| {
                let current = lib.organize_format.clone().unwrap_or_default();
                button(text(format!("{{{tag}}}")).size(11))
                    .on_press(Message::LibraryFormatChanged(
                        lib_id,
                        format!("{current}{{{tag}}}"),
                    ))
                    .padding([2, 6])
                    .style(theme::secondary)
                    .into()
            }))
            .spacing(4)
            .wrap(),
        ]
        .spacing(4);
        list = list.push(
            column![
                row![
                    column![
                        text(&lib.name).size(15),
                        text(lib.root_path.display().to_string())
                            .size(12)
                            .color(theme::MUTED),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    text(status).size(12).color(theme::MUTED),
                    button(text("Rescan").size(13))
                        .on_press_maybe(scanning.is_none().then_some(Message::Rescan(lib.id)))
                        .style(theme::secondary),
                    remove,
                ]
                .spacing(12)
                .align_y(Alignment::Center),
                organize,
            ]
            .spacing(8),
        );
    }
    if app.libraries.is_empty() {
        list = list.push(
            text("Add a folder containing your EPUB, CBZ, CBR or PDF files. Files stay where they are: calibrs only reads them.")
                .size(13)
                .color(theme::MUTED),
        );
    }

    let form = &app.new_library;
    let folder = form
        .path
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "No folder selected".into());
    let add = column![
        text("Add a library").size(14),
        row![
            button(text("Choose folder…").size(13))
                .on_press(Message::PickFolder)
                .style(theme::secondary),
            text(folder).size(13).color(theme::MUTED),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
        row![
            text_input("Name", &form.name)
                .on_input(Message::NewLibraryName)
                .padding(8)
                .width(240)
                .style(theme::input),
            pick_list(LibraryKind::ALL, Some(form.kind), Message::NewLibraryKind).padding(8),
            button(text("Add").size(14))
                .on_press_maybe(form.path.is_some().then_some(Message::AddLibrary))
                .padding([8, 18])
                .style(theme::primary),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
        text("Comics and Manga libraries group books by folder (one folder per series).")
            .size(12)
            .color(theme::MUTED),
    ]
    .spacing(10);

    column![list, Space::new().height(6), add]
        .spacing(10)
        .into()
}

fn readers(app: &App) -> Element<'_, Message> {
    let mut col = column![
        text("EPUBs can open in the built-in reader. Otherwise each format opens with the command below, or the system default application when it is empty. `{}` is replaced by the file path.")
            .size(12)
            .color(theme::MUTED)
    ]
    .spacing(10);
    for format in Format::ALL {
        let value = app
            .config
            .readers
            .get(format.as_str())
            .map(String::as_str)
            .unwrap_or("");
        let mut line = row![text(format.label()).width(60)]
            .spacing(10)
            .align_y(Alignment::Center);
        let builtin = *format == Format::Epub && app.config.epub_reader == EpubReader::Builtin;
        if *format == Format::Epub {
            line = line.push(
                pick_list(
                    EpubReader::ALL,
                    Some(app.config.epub_reader),
                    Message::EpubReaderChanged,
                )
                .padding(8),
            );
        }
        if !builtin {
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

    scrollable(
        column![
            card("Libraries", libraries(app)),
            card("UI", ui),
            card("Readers", readers(app)),
            card("Ebooks format", formats),
            card("General", general)
        ]
        .spacing(16)
        .padding([0, 20])
        .max_width(900),
    )
    .height(Length::Fill)
    .into()
}
