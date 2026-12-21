//! Library folders: the form adding one, and the options of one (the Libraries
//! screen itself is a grid of cards, see `app::library_pile`).

use crate::app::{App, Message};
use crate::theme;
use crate::views::grid;
use crate::views::settings::card;
use calibrs_core::model::{Id, Library, LibraryKind};
use calibrs_core::organize;
use iced::widget::{
    Space, button, column, container, pick_list, row, scrollable, text, text_input, toggler,
};
use iced::{Alignment, Element, Length};

fn page<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    scrollable(
        container(content)
            .padding([0, 20])
            .max_width(1100)
            .width(Length::Fill),
    )
    .height(Length::Fill)
    .into()
}

const FORM_WIDTH: f32 = 340.0;

fn centered_text<'a>(content: String, size: u32) -> iced::widget::Text<'a> {
    text(content)
        .size(size)
        .width(Length::Fill)
        .align_x(Alignment::Center)
}

/// Form adding a library folder: the folder shown as a pile of its covers.
fn add_view(app: &App) -> Element<'_, Message> {
    let form = &app.new_library;
    let cover = grid::card_view(&form.card, app.config.card_width, f32::INFINITY);
    let mut content = column![cover].spacing(12).align_x(Alignment::Center);

    match &form.path {
        None => {
            content = content.push(
                button(text("Choose folder…").size(14))
                    .on_press(Message::PickFolder)
                    .padding([8, 18])
                    .style(theme::primary),
            );
        }
        Some(path) => {
            content =
                content.push(centered_text(path.display().to_string(), 12).color(theme::MUTED));
            if let Some(preview) = form.preview.as_ref().filter(|p| p.total() > 0) {
                let formats = preview
                    .counts
                    .iter()
                    .map(|(format, n)| format!("{n} {}", format.label()))
                    .collect::<Vec<_>>()
                    .join(" · ");
                content = content.push(centered_text(formats, 12).color(theme::MUTED));
            }
            content = content.push(
                column![
                    text_input("Name", &form.name)
                        .on_input(Message::NewLibraryName)
                        .padding(8)
                        .style(theme::input),
                    pick_list(LibraryKind::ALL, Some(form.kind), Message::NewLibraryKind)
                        .padding(8)
                        .width(Length::Fill),
                    row![
                        button(text("Other folder…").size(14))
                            .on_press(Message::PickFolder)
                            .padding([8, 14])
                            .style(theme::secondary),
                        button(centered_text("Add library".into(), 14))
                            .on_press(Message::AddLibrary)
                            .padding([8, 18])
                            .width(Length::Fill)
                            .style(theme::primary),
                    ]
                    .spacing(8),
                ]
                .spacing(8)
                .width(FORM_WIDTH),
            );
        }
    }
    content = content.push(
        column![
            centered_text(
                "Files stay where they are: calibrs only reads them.".into(),
                12
            )
            .color(theme::MUTED),
            centered_text(
                "Comics and Manga libraries group books by folder (one folder per series).".into(),
                12
            )
            .color(theme::MUTED),
        ]
        .spacing(2)
        .width(FORM_WIDTH),
    );
    content.into()
}

/// Rough height of the add form below the cover, to center the page vertically.
const ADD_FORM_HEIGHT: f32 = 250.0;

/// The add form, centered in the window, and scrollable when the window is too small.
pub fn add_page(app: &App) -> Element<'_, Message> {
    iced::widget::responsive(move |size| {
        let height = grid::card_height(app.config.card_width) + ADD_FORM_HEIGHT;
        let top = ((size.height - height) / 2.0).max(20.0);
        scrollable(
            container(add_view(app))
                .center_x(Length::Fill)
                .padding(iced::Padding {
                    top,
                    ..iced::Padding::new(20.0)
                }),
        )
        .height(Length::Fill)
        .into()
    })
    .into()
}

/// Options of one library.
pub fn settings_view(app: &App, id: Id) -> Element<'_, Message> {
    let Some(lib) = app.libraries.iter().find(|l| l.id == id) else {
        return Space::new().into();
    };
    let scanning = app.scanning.get(&id);
    let remove: Element<'_, Message> = if app.confirm_remove == Some(id) {
        row![
            button(text("Confirm removal").size(13))
                .on_press(Message::RemoveLibrary(id))
                .style(theme::danger),
            button(text("Cancel").size(13))
                .on_press(Message::ConfirmRemove(None))
                .style(theme::secondary),
        ]
        .spacing(6)
        .into()
    } else {
        button(text("Remove").size(13))
            .on_press(Message::ConfirmRemove(Some(id)))
            .style(theme::danger)
            .into()
    };
    let folder = row![
        column![
            text(lib.root_path.display().to_string()).size(13),
            text(crate::app::library_status(lib, scanning))
                .size(12)
                .color(theme::MUTED),
        ]
        .spacing(2)
        .width(Length::Fill),
        button(text("Import files…").size(13))
            .on_press_maybe(scanning.is_none().then_some(Message::PickImport(id)))
            .style(theme::secondary),
        button(text("Rescan").size(13))
            .on_press_maybe(scanning.is_none().then_some(Message::Rescan(id)))
            .style(theme::secondary),
        remove,
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    let visibility = column![
        toggler(!lib.hidden)
            .label("Show in Home, the library types, the search and the metadata table")
            .on_toggle(move |shown| Message::SetLibraryHidden(id, !shown)),
        text("A hidden library is still scanned and synced with your devices; only browsing leaves it out.")
            .size(12)
            .color(theme::MUTED),
    ]
    .spacing(8);

    let settings = column![
        card("Folder", folder),
        card("Visibility", visibility),
        card("Organize files", organize_view(app, lib))
    ]
    .spacing(16)
    .width(Length::Fill);
    let content: Element<'_, Message> = match app.cards.first() {
        Some(pile) => row![
            container(grid::card_view(pile, app.config.card_width, f32::INFINITY)).padding(
                iced::Padding {
                    top: 8.0,
                    ..Default::default()
                }
            ),
            settings
        ]
        .spacing(24)
        .into(),
        None => settings.into(),
    };
    page(content)
}

/// One choice of the format list: a radio dot, a label and a description.
fn option<'a>(
    label: &'a str,
    detail: &'a str,
    selected: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let dot = container(Space::new())
        .width(14)
        .height(14)
        .style(theme::radio_dot(selected));
    button(
        row![
            dot,
            column![
                text(label).size(13),
                text(detail).size(11).color(theme::MUTED)
            ]
            .spacing(2),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    )
    .on_press(on_press)
    .padding([8, 12])
    .width(Length::Fill)
    .style(theme::option(selected))
    .into()
}

/// Path of a book relative to its library, with `/` separators.
fn display_path(path: &std::path::Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Where a few books of the library would go with the chosen format.
fn examples<'a>(app: &'a App, lib: &'a Library, format: &str) -> Element<'a, Message> {
    if app.organize_samples.is_empty() {
        return text("No book in this library yet.")
            .size(12)
            .color(theme::MUTED)
            .into();
    }
    column(app.organize_samples.iter().map(|book| {
        let current = book.path.strip_prefix(&lib.root_path).unwrap_or(&book.path);
        let target = organize::render(format, book);
        let target_line: Element<'_, Message> = if target == current {
            text(format!("{} (already in place)", display_path(&target)))
                .size(12)
                .color(theme::MUTED)
                .into()
        } else {
            text(display_path(&target)).size(12).into()
        };
        column![
            text(display_path(current)).size(11).color(theme::MUTED),
            row![text("→").size(12).color(theme::ACCENT), target_line].spacing(6),
        ]
        .spacing(2)
        .into()
    }))
    .spacing(10)
    .into()
}

/// Choice of the file layout: no moves, a preset or a custom format, with examples.
fn organize_view<'a>(app: &'a App, lib: &'a Library) -> Element<'a, Message> {
    let id = lib.id;
    let format = lib.organize_format.as_deref();
    let presets = organize::presets(lib.kind);
    let custom =
        app.organize_custom || format.is_some_and(|f| presets.iter().all(|p| p.format != f));

    let mut options = column![option(
        "Don't move files",
        "Files stay where they are.",
        !custom && format.is_none(),
        Message::OrganizePreset(id, None),
    )]
    .spacing(6);
    for preset in presets {
        options = options.push(option(
            preset.label,
            preset.format,
            !custom && format == Some(preset.format),
            Message::OrganizePreset(id, Some(preset.format)),
        ));
    }
    options = options.push(option(
        "Custom",
        "Write your own format from the tags below.",
        custom,
        Message::OrganizeCustom,
    ));

    let mut content = column![
        text("Files move to the path the format gives them when you save their metadata.")
            .size(12)
            .color(theme::MUTED),
        options,
    ]
    .spacing(12);

    if custom {
        let current = format.unwrap_or_default();
        content = content.push(
            column![
                text_input("{series}/{authors} - {title} ({published})", current)
                    .on_input(move |v| Message::LibraryFormatChanged(id, v))
                    .size(13)
                    .padding(8)
                    .style(theme::input),
                text("Click a tag to add it. A tag without a value disappears, along with its brackets.")
                    .size(11)
                    .color(theme::MUTED),
                row(organize::PLACEHOLDERS.iter().map(|tag| {
                    button(text(format!("{{{tag}}}")).size(11))
                        .on_press(Message::LibraryFormatChanged(
                            id,
                            format!("{current}{{{tag}}}"),
                        ))
                        .padding([2, 6])
                        .style(theme::secondary)
                        .into()
                }))
                .spacing(4)
                .wrap(),
            ]
            .spacing(6),
        );
    }

    if let Some(format) = format {
        content = content.push(
            column![
                text("Examples").size(14),
                examples(app, lib, format),
                row![
                    text("Existing files only move when you organize them.")
                        .size(11)
                        .color(theme::MUTED)
                        .width(Length::Fill),
                    button(text("Organize now").size(13))
                        .on_press_maybe((!app.upgrading).then_some(Message::OrganizeLibrary(id)))
                        .padding([6, 14])
                        .style(theme::primary),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            ]
            .spacing(10),
        );
    }
    content.into()
}
