//! Spreadsheet-like view to fix metadata of many books at once. Cells are
//! editable text inputs; edits stay pending until "Save" writes them into the
//! files. Only the visible rows are built.

use crate::app::{App, EditField, Message};
use crate::table::{ROW_HEIGHT, file_name, window};
use crate::theme;
use calibrs_core::model::Format;
use iced::widget::{
    Space, button, checkbox, column, container, responsive, row, scrollable, text, text_input,
};
use iced::{Alignment, Element, Length};

pub const TABLE_ID: &str = "metadata-table";
const CHECK_W: f32 = 36.0;
const INDEX_W: f32 = 64.0;

fn cell<'a>(
    value: &str,
    placeholder: &'a str,
    portion: u16,
    on_input: impl Fn(String) -> Message + 'a,
) -> Element<'a, Message> {
    text_input(placeholder, value)
        .on_input(on_input)
        .padding([6, 8])
        .size(13)
        .style(theme::input)
        .width(Length::FillPortion(portion))
        .into()
}

fn header<'a>(app: &'a App) -> Element<'a, Message> {
    let label = |s: &'a str, portion: u16| {
        text(s)
            .size(12)
            .color(theme::MUTED)
            .width(Length::FillPortion(portion))
    };
    container(
        row![
            checkbox(app.table.all_selected())
                .on_toggle(Message::TableSelectAll)
                .size(16)
                .width(CHECK_W),
            label("FILE", 2),
            label("TITLE", 4),
            label("AUTHORS", 3),
            label("SERIES", 3),
            text("#").size(12).color(theme::MUTED).width(INDEX_W),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding([8, 20])
    .into()
}

fn actions<'a>(app: &'a App) -> Element<'a, Message> {
    let t = &app.table;
    let selected = t.selected.len();
    let dirty = t.dirty_count();
    let bulk_input = |placeholder: &'a str, value: &'a str, on_input: fn(String) -> Message| {
        text_input(placeholder, value)
            .on_input(on_input)
            .on_submit(Message::TableApplyBulk)
            .padding([6, 10])
            .size(13)
            .width(190)
            .style(theme::input)
    };
    let apply = button(text("Apply").size(13))
        .padding([6, 14])
        .style(theme::secondary);
    let discard = button(text("Discard").size(13))
        .padding([6, 14])
        .style(theme::secondary);
    let save = button(
        text(if t.saving {
            "Saving…".to_owned()
        } else {
            format!("Save {dirty} change{}", if dirty == 1 { "" } else { "s" })
        })
        .size(13),
    )
    .padding([6, 16])
    .style(theme::primary);

    container(
        row![
            text(format!("{selected} selected"))
                .size(13)
                .color(theme::MUTED),
            bulk_input(
                "Set series for selected…",
                &t.bulk_series,
                Message::TableBulkSeries
            ),
            bulk_input(
                "Set authors for selected…",
                &t.bulk_authors,
                Message::TableBulkAuthors
            ),
            apply.on_press_maybe(
                (selected > 0
                    && !(t.bulk_series.trim().is_empty() && t.bulk_authors.trim().is_empty()))
                .then_some(Message::TableApplyBulk)
            ),
            Space::new().width(Length::Fill),
            discard.on_press_maybe((dirty > 0 && !t.saving).then_some(Message::TableDiscard)),
            save.on_press_maybe((dirty > 0 && !t.saving).then_some(Message::TableSave)),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .padding([0, 20])
    .into()
}

pub fn view(app: &App) -> Element<'_, Message> {
    let body = responsive(move |size| {
        let t = &app.table;
        let w = window(size.height, app.scroll_y, t.books.len());
        let mut rows = column![Space::new().height(w.top_space)];
        for book in &t.books[w.first..w.last] {
            let id = book.id;
            let form = t.form(book);
            let epub_note = if book.format == Format::Epub {
                ""
            } else {
                "  (database only)"
            };
            let line = row![
                checkbox(t.selected.contains(&id))
                    .on_toggle(move |_| Message::TableToggle(id))
                    .size(16)
                    .width(CHECK_W),
                container(
                    text(format!("{}{epub_note}", file_name(book)))
                        .size(12)
                        .color(theme::MUTED)
                )
                .clip(true)
                .width(Length::FillPortion(2)),
                cell(&form.title, "Title", 4, move |s| Message::TableEdit(
                    id,
                    EditField::Title,
                    s
                )),
                cell(&form.authors, "Authors (a, b)", 3, move |s| {
                    Message::TableEdit(id, EditField::Authors, s)
                }),
                cell(&form.series, "Series", 3, move |s| Message::TableEdit(
                    id,
                    EditField::Series,
                    s
                )),
                text_input("#", &form.index)
                    .on_input(move |s| Message::TableEdit(id, EditField::Index, s))
                    .padding([6, 8])
                    .size(13)
                    .style(theme::input)
                    .width(INDEX_W),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            rows = rows.push(
                container(line)
                    .height(ROW_HEIGHT)
                    .padding([0, 20])
                    .align_y(Alignment::Center)
                    .style(if t.is_dirty(id) {
                        theme::dirty_row
                    } else {
                        theme::clear_row
                    }),
            );
        }
        rows = rows.push(Space::new().height(w.bottom_space));
        scrollable(rows)
            .id(TABLE_ID)
            .on_scroll(Message::Scrolled)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    });

    if app.table.books.is_empty() {
        return container(text("No books to show").color(theme::MUTED))
            .center(Length::Fill)
            .into();
    }
    column![actions(app), header(app), body].spacing(8).into()
}
