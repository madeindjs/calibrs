//! Spreadsheet-like view to fix metadata of many books at once. Cells are
//! editable text inputs; edits stay pending until "Save" writes them into the
//! files. Only the visible rows are built.

use crate::app::{App, Message};
use crate::table::{Column, ROW_HEIGHT, file_name, window};
use crate::theme;
use calibrs_core::model::Format;
use iced::widget::{
    Space, button, checkbox, column, container, responsive, row, scrollable, text, text_input,
};
use iced::{Alignment, Element, Length};
use iced_aw::DropDown;

pub const TABLE_ID: &str = "metadata-table";
const CHECK_W: f32 = 36.0;
const INDEX_W: f32 = 64.0;

fn width(column: Column) -> Length {
    match column {
        Column::File => Length::FillPortion(2),
        Column::Title => Length::FillPortion(4),
        Column::Authors | Column::Series => Length::FillPortion(3),
        Column::Publisher => Length::FillPortion(2),
        Column::Index => Length::Fixed(INDEX_W),
        Column::Language => Length::Fixed(90.0),
        Column::Published => Length::Fixed(110.0),
    }
}

fn header<'a>(app: &'a App) -> Element<'a, Message> {
    let sorted = app.table.sort;
    let label = |column: Column| {
        let arrow = match sorted {
            Some((c, true)) if c == column => " ▲",
            Some((c, false)) if c == column => " ▼",
            _ => "",
        };
        button(text(format!("{}{arrow}", column.label())).size(12).color(
            if sorted.is_some_and(|(c, _)| c == column) {
                theme::ACCENT
            } else {
                theme::MUTED
            },
        ))
        .on_press(Message::TableSort(column))
        .padding([4, 8])
        .width(width(column))
        .style(theme::card)
    };
    let mut line = row![
        checkbox(app.table.all_selected())
            .on_toggle(Message::TableSelectAll)
            .size(16)
            .width(CHECK_W),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    for &column in &app.table.visible {
        line = line.push(label(column));
    }
    container(line).padding([4, 20]).into()
}

/// The "Columns (n)" button with its dropdown of checkboxes.
fn column_picker<'a>(app: &'a App) -> Element<'a, Message> {
    let t = &app.table;
    let trigger = button(text(format!("Columns ({}) ▾", t.visible.len())).size(13))
        .on_press(Message::TableColumnsMenu(!t.columns_open))
        .padding([6, 12])
        .style(theme::secondary);
    let entries = Column::ALL.map(|column| {
        checkbox(t.show(column))
            .label(column.label().to_lowercase())
            .on_toggle_maybe(
                (t.visible.len() > 1 || !t.show(column))
                    .then_some(move |_| Message::TableToggleColumn(column)),
            )
            .size(15)
            .text_size(13)
            .width(Length::Fill)
    });
    let menu =
        container(iced::widget::Column::with_children(entries.map(Element::from)).spacing(8))
            .padding(12)
            .width(180)
            .style(theme::menu);
    DropDown::new(trigger, menu, t.columns_open)
        .on_dismiss(Message::TableColumnsMenu(false))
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
            column_picker(app),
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
            let mut line = row![
                checkbox(t.selected.contains(&id))
                    .on_toggle(move |_| Message::TableToggle(id))
                    .size(16)
                    .width(CHECK_W),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            for &column in &t.visible {
                let cell: Element<'_, Message> = match column.field() {
                    Some(field) => text_input(column.label(), form.field(field))
                        .on_input(move |s| Message::TableEdit(id, field, s))
                        .padding([6, 8])
                        .size(13)
                        .style(theme::input)
                        .width(width(column))
                        .into(),
                    None => container(
                        text(format!("{}{epub_note}", file_name(book)))
                            .size(12)
                            .color(theme::MUTED),
                    )
                    .clip(true)
                    .width(width(column))
                    .into(),
                };
                line = line.push(cell);
            }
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
