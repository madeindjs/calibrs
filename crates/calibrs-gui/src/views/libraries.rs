//! Library folders: the form adding one, and the options of one (the Libraries
//! screen itself is a grid of cards, see `app::library_pile`).

use crate::app::{App, Message};
use crate::theme;
use crate::views::grid;
use crate::views::settings::card;
use calibrs_core::model::{Id, LibraryKind};
use iced::widget::{
    Space, button, column, container, pick_list, row, scrollable, text, text_input,
};
use iced::{Alignment, Element, Length};

fn page<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    scrollable(
        container(content)
            .padding([0, 20])
            .max_width(900)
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
        button(text("Rescan").size(13))
            .on_press_maybe(scanning.is_none().then_some(Message::Rescan(id)))
            .style(theme::secondary),
        remove,
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    let organize = column![
        row![
            text_input(
                "Organize files, e.g. {series}/{authors} - {title} ({published}) [{language}]",
                lib.organize_format.as_deref().unwrap_or(""),
            )
            .on_input(move |v| Message::LibraryFormatChanged(id, v))
            .size(13)
            .padding(6)
            .style(theme::input),
            button(text("Organize now").size(13))
                .on_press_maybe(
                    (lib.organize_format.is_some() && !app.upgrading)
                        .then_some(Message::OrganizeLibrary(id))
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
    .spacing(4);

    page(column![card("Folder", folder), card("Organize files", organize)].spacing(16))
}
