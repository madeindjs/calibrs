//! Spreadsheet-like view to fix metadata of many books at once. Cells are
//! editable text inputs; edits stay pending until "Save" writes them into the
//! files. Only the visible rows are built.

use crate::app::{App, Message};
use crate::table::{Column, FillMode, FillPreview, ROW_HEIGHT, cell_id, file_name, window};
use crate::theme;
use calibrs_core::model::{Format, Id};
use iced::advanced::widget::operation::{Focusable, Outcome, Scrollable};
use iced::advanced::widget::{Id as WidgetId, Operation};
use iced::widget::{
    Space, button, checkbox, column, container, keyed, mouse_area, opaque, responsive, row,
    scrollable, stack, text, text_input,
};
use iced::{Alignment, Element, Length, Rectangle, Vector};
use iced_aw::{ContextMenu, DropDown};

pub const TABLE_ID: &str = "metadata-table";
/// The first input of the "Update for all" dialog: the value, or the text to find.
pub const FILL_INPUT_ID: &str = "table-fill-input";
const FILL_REPLACE_ID: &str = "table-fill-replace";
/// Rows shown as examples of a find and replace.
const FILL_EXAMPLES: usize = 5;
const INDEX_W: f32 = 64.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum RowKey {
    Top,
    Book(Id),
    Bottom,
}

/// What the keyboard navigation needs to know of the screen.
#[derive(Debug, Clone)]
pub struct Probe {
    /// The focused widget that has an id.
    pub focused: Option<WidgetId>,
    /// Height of the visible part of the table and how far it is scrolled.
    pub viewport: Option<(f32, f32)>,
}

/// Operation reading the focused widget and the viewport of the table.
pub fn probe() -> impl Operation<Probe> {
    struct Reader(Probe);

    impl Operation<Probe> for Reader {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<Probe>)) {
            operate(self);
        }

        fn focusable(
            &mut self,
            id: Option<&WidgetId>,
            _bounds: Rectangle,
            state: &mut dyn Focusable,
        ) {
            if state.is_focused() && id.is_some() {
                self.0.focused = id.cloned();
            }
        }

        fn scrollable(
            &mut self,
            id: Option<&WidgetId>,
            bounds: Rectangle,
            _content_bounds: Rectangle,
            translation: Vector,
            _state: &mut dyn Scrollable,
        ) {
            if id == Some(&WidgetId::from(TABLE_ID)) {
                self.0.viewport = Some((bounds.height, translation.y));
            }
        }

        fn finish(&self) -> Outcome<Probe> {
            Outcome::Some(self.0.clone())
        }
    }

    Reader(Probe {
        focused: None,
        viewport: None,
    })
}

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
    let cell = |column: Column| -> Element<'a, Message> {
        if column.field().is_none() {
            return label(column).into();
        }
        ContextMenu::new(label(column), move || header_menu(column))
            .style(theme::context_menu_backdrop)
            .into()
    };
    let mut line = row![].spacing(8).align_y(Alignment::Center);
    for &column in &app.table.visible {
        line = line.push(cell(column));
    }
    container(line).padding([4, 20]).into()
}

/// The actions shown by a right click on a column header.
fn header_menu<'a>(column: Column) -> Element<'a, Message> {
    container(
        button(text("Update for all…").size(13))
            .on_press(Message::TableFillOpen(column))
            .width(Length::Fill)
            .padding([7, 12])
            .style(theme::menu_item),
    )
    .padding(4)
    .width(200)
    .style(theme::menu)
    .into()
}

/// Draw the "Update for all" dialog over `content`; clicking outside of it
/// cancels.
pub fn fill_overlay<'a>(app: &'a App, content: Element<'a, Message>) -> Element<'a, Message> {
    let Some(fill) = &app.table.fill else {
        return content;
    };
    let count = app.table.books.len();
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    let mode = |label, m: FillMode| {
        button(text(label).size(13))
            .on_press(Message::TableFillMode(m))
            .padding([6, 12])
            .style(theme::nav(fill.mode == m))
    };
    let modes = row![
        mode("Same value", FillMode::Set),
        mode("Find and replace", FillMode::Replace),
        mode("From file name", FillMode::FromFile),
    ]
    .spacing(4);
    let input = |placeholder, value, id, on_input: fn(String) -> Message| {
        text_input(placeholder, value)
            .id(id)
            .on_input(on_input)
            .on_submit(Message::TableFillApply)
            .padding(8)
            .style(theme::input)
    };
    let preview = app.table.fill_preview(FILL_EXAMPLES);
    let changed = preview.as_ref().map_or(0, |p| p.changed);
    let (hint, body): (String, Element<'a, Message>) = match fill.mode {
        FillMode::Set => (
            format!(
                "The value is set on the {count} row{} of the table. Nothing is written \
                 until you save.",
                plural(count)
            ),
            input(
                fill.column.label(),
                &fill.value,
                FILL_INPUT_ID,
                Message::TableFillInput,
            )
            .into(),
        ),
        FillMode::Replace => {
            let mut body = column![
                input("Find", &fill.find, FILL_INPUT_ID, Message::TableFillFind),
                input(
                    "Replace with",
                    &fill.replace,
                    FILL_REPLACE_ID,
                    Message::TableFillReplace,
                ),
            ]
            .spacing(8);
            if !fill.find.is_empty() {
                body = body.push(fill_examples(
                    preview.as_ref(),
                    count,
                    fill.mode == FillMode::FromFile,
                ));
            }
            (
                "Every occurrence is replaced, matching case. Nothing is written until \
                 you save."
                    .into(),
                body.into(),
            )
        }
        FillMode::FromFile => {
            let mut body = column![input(
                "Pattern, e.g. ({})",
                &fill.pattern,
                FILL_INPUT_ID,
                Message::TableFillPattern,
            )]
            .spacing(8);
            if !fill.pattern.is_empty() {
                body = body.push(match &preview {
                    None => text("The pattern needs exactly one {}")
                        .size(12)
                        .color(theme::WARNING)
                        .into(),
                    Some(_) => {
                        fill_examples(preview.as_ref(), count, fill.mode == FillMode::FromFile)
                    }
                });
            }
            (
                "{} marks the part of the file name to take and * matches any text: ({}) \
                 takes 2000 from \"One Piece T01 (2000) [VF]\". Rows that do not match \
                 are left alone. Nothing is written until you save."
                    .into(),
                body.into(),
            )
        }
    };
    let can_apply = fill.mode == FillMode::Set || changed > 0;
    let shade = mouse_area(
        container(Space::new())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(theme::fade(0.7)),
    )
    .on_press(Message::TableFillCancel);
    let panel = column![
        column![
            text(format!(
                "Update {} for all",
                fill.column.label().to_lowercase()
            ))
            .size(20),
            text(hint).size(12).color(theme::MUTED),
        ]
        .spacing(4),
        modes,
        body,
        row![
            Space::new().width(Length::Fill),
            button(text("Cancel"))
                .on_press(Message::TableFillCancel)
                .padding([8, 16])
                .style(theme::secondary),
            button(text(match fill.mode {
                FillMode::Set => "Apply".to_owned(),
                FillMode::Replace => format!("Replace in {changed} row{}", plural(changed)),
                FillMode::FromFile => format!("Update {changed} row{}", plural(changed)),
            }))
            .on_press_maybe(can_apply.then_some(Message::TableFillApply))
            .padding([8, 22])
            .style(theme::primary),
        ]
        .spacing(10),
    ]
    .spacing(18)
    .width(460);
    stack![
        content,
        opaque(shade),
        container(opaque(
            container(panel).padding(24).style(theme::details_card)
        ))
        .center(Length::Fill),
    ]
    .into()
}

/// The rows a find and replace would change, as "before → after" lines.
fn fill_examples<'a>(
    preview: Option<&FillPreview>,
    count: usize,
    from_file: bool,
) -> Element<'a, Message> {
    let Some(preview) = preview.filter(|p| p.changed > 0) else {
        let matched = preview.is_some_and(|p| p.unmatched < count);
        return text(if matched {
            "Every matching row already has this value"
        } else {
            "No match in the table"
        })
        .size(12)
        .color(theme::MUTED)
        .into();
    };
    let shown = |s: &str| {
        if s.is_empty() {
            "(empty)".to_owned()
        } else {
            s.to_owned()
        }
    };
    let mut lines = column![
        text(format!(
            "{} of {count} rows change, for example:",
            preview.changed
        ))
        .size(12)
        .color(theme::MUTED)
    ]
    .spacing(6);
    for (before, after) in &preview.examples {
        lines = lines.push(
            row![
                text(shown(before))
                    .size(12)
                    .color(theme::MUTED)
                    .width(Length::FillPortion(1)),
                text("→").size(12).color(theme::MUTED),
                text(shown(after)).size(12).width(Length::FillPortion(1)),
            ]
            .spacing(8),
        );
    }
    if preview.changed > preview.examples.len() {
        lines = lines.push(
            text(format!(
                "…and {} more",
                preview.changed - preview.examples.len()
            ))
            .size(12)
            .color(theme::MUTED),
        );
    }
    if from_file && preview.unmatched > 0 {
        lines = lines.push(
            text(format!(
                "{} row{} do not match and stay as they are",
                preview.unmatched,
                if preview.unmatched == 1 { "" } else { "s" }
            ))
            .size(12)
            .color(theme::WARNING),
        );
    }
    container(lines).padding([4, 2]).into()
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
    let dirty = t.dirty_count();
    let discard = button(text("Discard").size(13))
        .padding([6, 14])
        .style(theme::secondary);
    let save = button(
        text(if let Some((done, total)) = app.saving {
            format!("Saving… {done}/{total}")
        } else {
            format!("Save {dirty} change{}", if dirty == 1 { "" } else { "s" })
        })
        .size(13),
    )
    .padding([6, 16])
    .style(theme::primary);

    container(
        row![
            Space::new().width(Length::Fill),
            column_picker(app),
            discard.on_press_maybe(
                (dirty > 0 && app.saving.is_none()).then_some(Message::TableDiscard)
            ),
            save.on_press_maybe((dirty > 0 && app.saving.is_none()).then_some(Message::TableSave)),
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
        // Keyed by book, so that the focus follows a row when the window of
        // built rows moves while scrolling.
        let mut rows = keyed::Column::new().push(RowKey::Top, Space::new().height(w.top_space));
        for book in &t.books[w.first..w.last] {
            let id = book.id;
            let form = t.form(book);
            let mut line = row![].spacing(8).align_y(Alignment::Center);
            for &column in &t.visible {
                let cell: Element<'_, Message> = match column.field() {
                    Some(field) => text_input(column.label(), form.field(field))
                        .id(cell_id(id, column))
                        .on_input(move |s| Message::TableEdit(id, field, s))
                        .padding([6, 8])
                        .size(13)
                        .style(theme::input)
                        .width(width(column))
                        .into(),
                    None => container(text(file_name(book)).size(12).color(theme::MUTED))
                        .clip(true)
                        .width(width(column))
                        .into(),
                };
                line = line.push(cell);
            }
            rows = rows.push(
                RowKey::Book(id),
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
        rows = rows.push(RowKey::Bottom, Space::new().height(w.bottom_space));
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
    let cbr = app
        .table
        .books
        .iter()
        .filter(|b| b.format == Format::Cbr && app.table.is_dirty(b.id))
        .count();
    let mut page = column![actions(app), header(app), body].spacing(8);
    if cbr > 0 {
        page = page.push(
            container(
                text(format!(
                    "{cbr} file{} will be migrated from CBR to CBZ to store metadata",
                    if cbr == 1 { "" } else { "s" }
                ))
                .size(13)
                .color(theme::WARNING),
            )
            .padding([4, 20]),
        );
    }
    page.into()
}
