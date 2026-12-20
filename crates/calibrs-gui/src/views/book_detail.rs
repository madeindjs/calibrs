use crate::app::{App, EditField, EditForm, Message, Route};
use crate::theme;
use crate::views::backdrop::backdrop;
use crate::views::file_size;
use calibrs_core::model::{Book, Format, ReadStatus, ReaderKind};
use iced::widget::{
    Space, button, column, container, image, pick_list, row, scrollable, stack, text, text_input,
};
use iced::{Alignment, ContentFit, Element, Length};

fn field<'a>(label: &'a str, value: String) -> Element<'a, Message> {
    row![
        text(label).size(13).color(theme::MUTED).width(110),
        text(value).size(13)
    ]
    .spacing(10)
    .into()
}

fn edit_form<'a>(form: &'a EditForm, book: &Book, saving: bool) -> Element<'a, Message> {
    let input = |label: &'static str, value: &str, f: EditField| -> Element<'_, Message> {
        column![
            text(label).size(12).color(theme::MUTED),
            text_input(label, value)
                .on_input(move |v| Message::EditField(f, v))
                .on_submit(Message::SaveEdit)
                .padding(8)
                .style(theme::input),
        ]
        .spacing(4)
        .into()
    };
    let cover_button: Element<'a, Message> = if book.format == Format::Epub {
        button(text("Change cover…"))
            .on_press(Message::PickCover)
            .padding([8, 18])
            .style(theme::secondary)
            .into()
    } else {
        Space::new().into()
    };
    column![
        input("Title", &form.title, EditField::Title),
        input(
            "Authors (comma separated)",
            &form.authors,
            EditField::Authors
        ),
        row![
            container(input("Series", &form.series, EditField::Series))
                .width(Length::FillPortion(3)),
            container(input("Number", &form.index, EditField::Index)).width(Length::FillPortion(1)),
        ]
        .spacing(10),
        input("Description", &form.description, EditField::Description),
        text(if book.format.writes_metadata() {
            "Edits are saved into the file and are not overwritten by rescans."
        } else {
            "Edited metadata is kept in the database only and is not overwritten by rescans."
        })
        .size(12)
        .color(theme::MUTED),
        cover_button,
        row![
            button(text(if saving { "Saving…" } else { "Save" }))
                .on_press_maybe((!saving).then_some(Message::SaveEdit))
                .padding([8, 18])
                .style(theme::primary),
            button(text("Cancel"))
                .on_press(Message::CancelEdit)
                .padding([8, 18])
                .style(theme::secondary),
        ]
        .spacing(10),
    ]
    .spacing(12)
    .max_width(640)
    .into()
}

fn details<'a>(app: &App, book: &'a Book) -> Element<'a, Message> {
    let mut title = column![text(&book.title).size(28)].spacing(6);
    if let Some(series) = &book.series_name {
        let label = match book.number_label() {
            Some(n) => format!("{series} · {n}"),
            None => series.clone(),
        };
        let link = button(text(label).size(15).color(theme::ACCENT))
            .padding(0)
            .style(theme::card);
        title = title.push(match book.series_id {
            Some(id) => link.on_press(Message::Navigate(Route::SeriesDetail(id))),
            None => link,
        });
    }
    if !book.authors.is_empty() {
        let authors = book.authors.iter().map(|a| {
            button(text(a).size(15))
                .on_press(Message::SearchChanged(a.clone()))
                .padding([2, 6])
                .style(theme::card)
                .into()
        });
        title = title.push(row(authors).spacing(4));
    }

    // Resume where the built-in reader left the book.
    let builtin = app.config.reader_kind(book.format) == ReaderKind::Builtin;
    let read_label = match app.book_progress {
        Some(f) if builtin && f > 0.0 && f < 0.99 => format!("▶  Continue ({:.0}%)", f * 100.0),
        _ => "▶  Read".to_owned(),
    };
    let mut actions = row![
        button(text(read_label))
            .on_press(Message::OpenBook(book.id))
            .padding([8, 22])
            .style(theme::primary),
        button(text("Show in folder"))
            .on_press(Message::RevealBook(book.id))
            .padding([8, 16])
            .style(theme::secondary),
        pick_list(ReadStatus::ALL, Some(book.read_status), move |s| {
            Message::SetReadStatus(book.id, s)
        })
        .padding([8, 12]),
        button(text("Edit"))
            .on_press(Message::StartEdit)
            .padding([8, 16])
            .style(theme::secondary),
    ]
    .spacing(10)
    .align_y(Alignment::Center);
    if book.format == Format::Cbr {
        actions = actions.push(
            button(text("Convert to CBZ"))
                .on_press(Message::ConvertBook(book.id))
                .padding([8, 16])
                .style(theme::secondary),
        );
    }

    if app.can_send(book) {
        actions = actions.push(
            button(text("Send to Kobo"))
                .on_press(Message::SendToKobo(book.id))
                .padding([8, 16])
                .style(theme::secondary),
        );
    } else if app.can_resend(book) {
        actions = actions.push(
            button(text("Resend to Kobo"))
                .on_press(Message::ResendToKobo(book.id))
                .padding([8, 16])
                .style(theme::secondary),
        );
    }

    let mut meta = column![
        field("Format", book.format.label().to_owned()),
        field("Size", file_size(book.size)),
    ]
    .spacing(6);
    if let Some(p) = book.page_count {
        meta = meta.push(field("Pages", p.to_string()));
    }
    if let Some(l) = &book.language {
        meta = meta.push(field("Language", l.clone()));
    }
    if let Some(p) = &book.publisher {
        meta = meta.push(field("Publisher", p.clone()));
    }
    if let Some(d) = &book.published_at {
        meta = meta.push(field("Published", d.clone()));
    }
    meta = meta.push(field("File", book.path.display().to_string()));
    if book.meta_locked {
        meta = meta.push(field("Metadata", "edited manually".into()));
    }

    let mut col = column![title, actions].spacing(20);
    if let Some(desc) = &book.description {
        col = col.push(container(text(desc).size(14)).max_width(720));
    }
    col.push(container(meta).padding(14).style(theme::panel))
        .into()
}

pub fn view(app: &App) -> Element<'_, Message> {
    let Some(book) = &app.book else {
        return text("Loading…").into();
    };
    let cover: Element<'_, Message> = match &book.cover_path {
        Some(p) => image(image::Handle::from_path(p))
            .width(240)
            .height(360)
            .content_fit(ContentFit::Cover)
            .border_radius(8.0)
            .into(),
        None => container(text(book.format.label()).size(28))
            .center(Length::Fill)
            .width(240)
            .height(360)
            .style(theme::placeholder_cover)
            .into(),
    };
    let right = match &app.edit {
        Some(form) => edit_form(form, book, app.saving.is_some()),
        None => details(app, book),
    };
    stack![
        backdrop(app.backdrop_pages(&book.path)).scrolling(app.scrolling_pages()),
        scrollable(
            row![
                column![cover, Space::new()].spacing(0),
                container(right).padding(24).style(theme::details_card)
            ]
            .spacing(32)
            .padding(24),
        )
        .height(Length::Fill)
    ]
    .into()
}
