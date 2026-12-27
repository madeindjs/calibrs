//! State of the batch metadata table: the books shown, the pending (unsaved)
//! cell edits and the column setup. Pure logic, no widgets.

use crate::app::{EditField, EditForm};
use calibrs_core::model::{Book, BookEdit, Id};
use iced::widget::Id as WidgetId;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    File,
    Title,
    Authors,
    Series,
    Index,
    Language,
    Publisher,
    Published,
}

impl Column {
    /// Every column, in display order.
    pub const ALL: [Column; 8] = [
        Column::File,
        Column::Title,
        Column::Authors,
        Column::Series,
        Column::Index,
        Column::Language,
        Column::Publisher,
        Column::Published,
    ];
    pub const DEFAULT: [Column; 5] = [
        Column::File,
        Column::Title,
        Column::Authors,
        Column::Series,
        Column::Index,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Column::File => "FILE",
            Column::Title => "TITLE",
            Column::Authors => "AUTHORS",
            Column::Series => "SERIES",
            Column::Index => "#",
            Column::Language => "LANGUAGE",
            Column::Publisher => "PUBLISHER",
            Column::Published => "PUBLISHED",
        }
    }

    /// Name stored in the config file.
    pub fn key(self) -> &'static str {
        match self {
            Column::File => "file",
            Column::Title => "title",
            Column::Authors => "authors",
            Column::Series => "series",
            Column::Index => "index",
            Column::Language => "language",
            Column::Publisher => "publisher",
            Column::Published => "published",
        }
    }

    pub fn field(self) -> Option<EditField> {
        Some(match self {
            Column::Title => EditField::Title,
            Column::Authors => EditField::Authors,
            Column::Series => EditField::Series,
            Column::Index => EditField::Index,
            Column::Language => EditField::Language,
            Column::Publisher => EditField::Publisher,
            Column::Published => EditField::Published,
            Column::File => return None,
        })
    }
}

pub struct TableState {
    /// Column the rows are sorted by (`true` = ascending). `None` keeps the
    /// order of the query. Sorting uses the stored values, not pending edits,
    /// so a row never jumps away while you type in it.
    pub sort: Option<(Column, bool)>,
    /// Columns currently shown, in display order.
    pub visible: Vec<Column>,
    /// Is the "Columns" dropdown open?
    pub columns_open: bool,
    pub books: Vec<Book>,
    /// Edited rows only; a row whose draft equals the stored values is removed.
    pub drafts: HashMap<Id, EditForm>,
    /// The open "Update for all" dialog.
    pub fill: Option<Fill>,
}

/// How the "Update for all" dialog changes the cells of a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillMode {
    /// Every cell gets the same value.
    Set,
    /// Every occurrence of a text is replaced in each cell.
    Replace,
    /// Each cell takes a part of the file name, picked by a pattern.
    FromFile,
}

/// The state of the "Update for all" dialog.
#[derive(Debug, Clone, PartialEq)]
pub struct Fill {
    pub column: Column,
    pub mode: FillMode,
    /// The value of the `Set` mode.
    pub value: String,
    /// The text searched by the `Replace` mode (case-sensitive) and what
    /// replaces it.
    pub find: String,
    pub replace: String,
    /// The pattern of the `FromFile` mode, see [`FilePattern`].
    pub pattern: String,
}

/// A way to change the cells, ready to run on many rows.
enum Rule<'a> {
    Set(&'a str),
    Replace(&'a str, &'a str),
    Extract(FilePattern),
}

impl Fill {
    /// `None` when the dialog cannot change anything yet (nothing to find, or
    /// an invalid pattern).
    fn rule(&self) -> Option<Rule<'_>> {
        match self.mode {
            FillMode::Set => Some(Rule::Set(&self.value)),
            FillMode::Replace if self.find.is_empty() => None,
            FillMode::Replace => Some(Rule::Replace(&self.find, &self.replace)),
            FillMode::FromFile => FilePattern::new(&self.pattern).map(Rule::Extract),
        }
    }
}

impl Rule<'_> {
    /// The new value of a cell, `None` when it is left alone.
    fn apply(&self, current: &str, book: &Book) -> Option<String> {
        match self {
            Rule::Set(value) => Some((*value).to_owned()),
            Rule::Replace(find, _) if !current.contains(find) => None,
            Rule::Replace(find, with) => Some(current.replace(find, with)),
            Rule::Extract(pattern) => pattern.extract(&file_stem(book)),
        }
    }
}

/// A pattern picking a part of a file name: `{}` marks the part to take, `*`
/// matches any text, anything else must be found as is. It may match
/// anywhere in the name (without its extension): `({})` takes `2000` from
/// `One Piece T01 (2000) [VF]`.
pub struct FilePattern(regex::Regex);

impl FilePattern {
    /// `None` unless the pattern has exactly one `{}`.
    pub fn new(pattern: &str) -> Option<FilePattern> {
        let parts: Vec<&str> = pattern.split("{}").collect();
        let [before, after] = parts[..] else {
            return None;
        };
        let literal = |s: &str| {
            s.split('*')
                .map(regex::escape)
                .collect::<Vec<_>>()
                .join(".*?")
        };
        // Shortest part, unless nothing follows it: then take the rest of the name.
        let part = if after.is_empty() { "(.+)" } else { "(.+?)" };
        let re = format!("{}{part}{}", literal(before), literal(after));
        regex::Regex::new(&re).ok().map(FilePattern)
    }

    /// The part of `name` marked by `{}`, trimmed; `None` when the name does
    /// not match.
    pub fn extract(&self, name: &str) -> Option<String> {
        let part = self.0.captures(name)?.get(1)?.as_str().trim();
        (!part.is_empty()).then(|| part.to_owned())
    }
}

/// What applying the "Update for all" dialog would do.
#[derive(Debug, PartialEq)]
pub struct FillPreview {
    /// Rows whose value would change.
    pub changed: usize,
    /// Rows left alone because they do not match.
    pub unmatched: usize,
    /// A few of the changed rows: the value before (the file name when taking
    /// from it) and after.
    pub examples: Vec<(String, String)>,
}

impl Default for TableState {
    fn default() -> Self {
        TableState {
            books: Vec::new(),
            drafts: HashMap::new(),
            sort: None,
            visible: Column::DEFAULT.to_vec(),
            columns_open: false,
            fill: None,
        }
    }
}

impl TableState {
    /// Replace the rows (after a query), keeping drafts and selection of the
    /// rows that are still there.
    pub fn set_books(&mut self, books: Vec<Book>) {
        let ids: HashSet<Id> = books.iter().map(|b| b.id).collect();
        self.drafts.retain(|id, _| ids.contains(id));
        self.books = books;
        self.apply_sort();
        let stale: Vec<Id> = self
            .drafts
            .iter()
            .filter(|(id, d)| {
                self.book(**id)
                    .is_some_and(|b| EditForm::from_book(b) == **d)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            self.drafts.remove(&id);
        }
    }

    /// Click on a column header: sort ascending, or flip the direction.
    pub fn sort_by(&mut self, column: Column) {
        self.sort = match self.sort {
            Some((c, asc)) if c == column => Some((c, !asc)),
            _ => Some((column, true)),
        };
        self.apply_sort();
    }

    pub fn show(&self, column: Column) -> bool {
        self.visible.contains(&column)
    }

    /// Show or hide a column. The last visible column cannot be hidden.
    pub fn toggle_column(&mut self, column: Column) {
        if self.show(column) {
            if self.visible.len() > 1 {
                self.visible.retain(|c| *c != column);
                if self.sort.is_some_and(|(c, _)| c == column) {
                    self.sort = None;
                }
            }
        } else {
            self.visible.push(column);
            self.visible
                .sort_by_key(|c| Column::ALL.iter().position(|e| e == c));
        }
    }

    pub fn visible_keys(&self) -> Vec<String> {
        self.visible.iter().map(|c| c.key().to_owned()).collect()
    }

    /// Restore the columns saved in the config; unknown or empty lists give
    /// the default columns.
    pub fn set_visible_from_keys(&mut self, keys: &[String]) {
        self.visible = Column::ALL
            .into_iter()
            .filter(|c| keys.iter().any(|k| k == c.key()))
            .collect();
        if self.visible.is_empty() {
            self.visible = Column::DEFAULT.to_vec();
        }
    }

    fn apply_sort(&mut self) {
        use std::cmp::Ordering;
        let Some((column, asc)) = self.sort else {
            return;
        };
        let text = |s: &str| s.to_lowercase();
        // Missing values go last whatever the direction.
        fn opt<T>(
            a: Option<T>,
            b: Option<T>,
            asc: bool,
            cmp: impl Fn(&T, &T) -> Ordering,
        ) -> Ordering {
            match (a, b) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(x), Some(y)) => {
                    let o = cmp(&x, &y);
                    if asc { o } else { o.reverse() }
                }
            }
        }
        let nat = |a: &String, b: &String| natord::compare(&text(a), &text(b));
        self.books.sort_by(|a, b| match column {
            Column::File => {
                let o = nat(&file_name(a), &file_name(b));
                if asc { o } else { o.reverse() }
            }
            Column::Title => {
                let o = nat(&a.title, &b.title);
                if asc { o } else { o.reverse() }
            }
            Column::Authors => opt(
                Some(a.authors.join(", ")).filter(|s| !s.is_empty()),
                Some(b.authors.join(", ")).filter(|s| !s.is_empty()),
                asc,
                nat,
            ),
            Column::Series => opt(a.series_name.clone(), b.series_name.clone(), asc, nat),
            Column::Index => opt(a.series_index, b.series_index, asc, |x, y| x.total_cmp(y)),
            Column::Language => opt(a.language.clone(), b.language.clone(), asc, nat),
            Column::Publisher => opt(a.publisher.clone(), b.publisher.clone(), asc, nat),
            Column::Published => opt(a.published_at.clone(), b.published_at.clone(), asc, nat),
        });
    }

    fn book(&self, id: Id) -> Option<&Book> {
        self.books.iter().find(|b| b.id == id)
    }

    /// The values to show for a row: the draft if any, else the stored ones.
    pub fn form(&self, book: &Book) -> EditForm {
        self.drafts
            .get(&book.id)
            .cloned()
            .unwrap_or_else(|| EditForm::from_book(book))
    }

    pub fn is_dirty(&self, id: Id) -> bool {
        self.drafts.contains_key(&id)
    }

    pub fn dirty_count(&self) -> usize {
        self.drafts.len()
    }

    fn update_draft(&mut self, id: Id, change: impl FnOnce(&mut EditForm)) {
        let Some(book) = self.book(id) else { return };
        let original = EditForm::from_book(book);
        let mut form = self
            .drafts
            .get(&id)
            .cloned()
            .unwrap_or_else(|| original.clone());
        change(&mut form);
        if form == original {
            self.drafts.remove(&id);
        } else {
            self.drafts.insert(id, form);
        }
    }

    pub fn edit(&mut self, id: Id, field: EditField, value: String) {
        self.update_draft(id, |f| *f.field_mut(field) = value);
    }

    /// Open the "Update for all" dialog of an editable column, starting from
    /// the value of the first row.
    pub fn open_fill(&mut self, column: Column) {
        let Some(field) = column.field() else { return };
        let value = self
            .books
            .first()
            .map(|b| self.form(b).field(field).to_owned())
            .unwrap_or_default();
        self.fill = Some(Fill {
            column,
            mode: FillMode::Set,
            value,
            find: String::new(),
            replace: String::new(),
            pattern: String::new(),
        });
    }

    /// The rows the "Update for all" dialog would change, with up to `limit`
    /// examples. `None` when it cannot change anything yet.
    pub fn fill_preview(&self, limit: usize) -> Option<FillPreview> {
        let fill = self.fill.as_ref()?;
        let field = fill.column.field()?;
        let rule = fill.rule()?;
        let mut preview = FillPreview {
            changed: 0,
            unmatched: 0,
            examples: Vec::new(),
        };
        for book in &self.books {
            let form = self.form(book);
            let before = form.field(field);
            match rule.apply(before, book) {
                None => preview.unmatched += 1,
                Some(after) if after == before => {}
                Some(after) => {
                    preview.changed += 1;
                    if preview.examples.len() < limit {
                        let shown = match fill.mode {
                            FillMode::FromFile => file_stem(book),
                            _ => before.to_owned(),
                        };
                        preview.examples.push((shown, after));
                    }
                }
            }
        }
        Some(preview)
    }

    /// Apply the "Update for all" dialog to every row, as pending edits.
    pub fn apply_fill(&mut self) {
        let Some(fill) = self.fill.take() else {
            return;
        };
        let (Some(field), Some(rule)) = (fill.column.field(), fill.rule()) else {
            return;
        };
        let changes: Vec<(Id, String)> = self
            .books
            .iter()
            .filter_map(|b| rule.apply(self.form(b).field(field), b).map(|v| (b.id, v)))
            .collect();
        for (id, value) in changes {
            self.edit(id, field, value);
        }
    }

    pub fn discard(&mut self) {
        self.drafts.clear();
    }

    /// The shown columns whose cells can be edited (and so focused).
    pub fn editable_columns(&self) -> Vec<Column> {
        self.visible
            .iter()
            .copied()
            .filter(|c| c.field().is_some())
            .collect()
    }

    /// The cell (row index and column) owning the widget `id`, looking at the
    /// rows from `first` to `last` (exclusive) only.
    pub fn locate(&self, id: &WidgetId, first: usize, last: usize) -> Option<(usize, Column)> {
        let columns = self.editable_columns();
        let last = last.min(self.books.len());
        (first..last).find_map(|row| {
            let book = self.books[row].id;
            columns
                .iter()
                .copied()
                .find(|&c| cell_id(book, c) == *id)
                .map(|c| (row, c))
        })
    }

    /// The cell reached from `(row, column)` by an arrow or tab key, `None`
    /// at the edges of the table.
    pub fn neighbour(&self, (row, column): (usize, Column), step: Step) -> Option<(usize, Column)> {
        let columns = self.editable_columns();
        let at = columns.iter().position(|&c| c == column)?;
        let rows = self.books.len();
        match step {
            Step::Up => row.checked_sub(1).map(|r| (r, column)),
            Step::Down => (row + 1 < rows).then(|| (row + 1, column)),
            Step::Next if at + 1 < columns.len() => Some((row, columns[at + 1])),
            Step::Next => (row + 1 < rows).then(|| (row + 1, columns[0])),
            Step::Previous if at > 0 => Some((row, columns[at - 1])),
            Step::Previous => row.checked_sub(1).map(|r| (r, columns[columns.len() - 1])),
        }
    }

    /// The edits to save, in table order. Fails on the first invalid row.
    pub fn pending_edits(&self) -> Result<Vec<(Id, BookEdit)>, String> {
        self.books
            .iter()
            .filter_map(|b| self.drafts.get(&b.id).map(|d| (b, d)))
            .map(|(b, d)| {
                if d.title.trim().is_empty() {
                    Err(format!("The title of {} cannot be empty", file_name(b)))
                } else {
                    Ok((b.id, d.to_edit()))
                }
            })
            .collect()
    }
}

pub fn file_name(b: &Book) -> String {
    b.path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The file name without its extension.
fn file_stem(b: &Book) -> String {
    b.path
        .file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Key moving the focus from a cell to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Up,
    Down,
    /// The cell on the right, or the first one of the next row.
    Next,
    /// The cell on the left, or the last one of the previous row.
    Previous,
}

/// Widget id of the input of a cell, to focus it.
pub fn cell_id(book: Id, column: Column) -> WidgetId {
    WidgetId::from(format!("table-cell-{book}-{}", column.key()))
}

pub const ROW_HEIGHT: f32 = 42.0;
const BUFFER_ROWS: usize = 4;

/// The scroll offset that brings `row` into a viewport of `height` scrolled at
/// `scroll_y`, `None` when it is already fully visible.
pub fn scroll_to_row(row: usize, scroll_y: f32, height: f32) -> Option<f32> {
    let top = row as f32 * ROW_HEIGHT;
    let bottom = top + ROW_HEIGHT;
    if top < scroll_y {
        Some(top)
    } else if bottom > scroll_y + height {
        Some((bottom - height).max(0.0))
    } else {
        None
    }
}

#[derive(Debug, PartialEq)]
pub struct Window {
    pub first: usize,
    /// Exclusive.
    pub last: usize,
    pub top_space: f32,
    pub bottom_space: f32,
}

/// Rows to build for a viewport of `height` scrolled at `scroll_y`.
pub fn window(height: f32, scroll_y: f32, count: usize) -> Window {
    let first = ((scroll_y.max(0.0) / ROW_HEIGHT).floor() as usize)
        .saturating_sub(BUFFER_ROWS)
        .min(count);
    let last =
        (((scroll_y.max(0.0) + height) / ROW_HEIGHT).ceil() as usize + BUFFER_ROWS).min(count);
    Window {
        first,
        last,
        top_space: first as f32 * ROW_HEIGHT,
        bottom_space: (count - last) as f32 * ROW_HEIGHT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use calibrs_core::model::{Format, ReadStatus};
    use std::path::PathBuf;

    fn book(id: Id, title: &str) -> Book {
        Book {
            id,
            library_id: 1,
            series_id: None,
            series_name: None,
            path: PathBuf::from(format!("/lib/{id}.epub")),
            format: Format::Epub,
            size: 0,
            mtime: 0,
            title: title.into(),
            authors: vec!["Old Author".into()],
            series_index: None,
            volume: None,
            chapter: None,
            description: None,
            language: None,
            publisher: None,
            published_at: None,
            page_count: None,
            cover_path: None,
            read_status: ReadStatus::Unread,
            added_at: 0,
            meta_locked: false,
            epub_version: None,
            progress: None,
        }
    }

    fn state() -> TableState {
        let mut t = TableState::default();
        t.set_books(vec![book(1, "A"), book(2, "B"), book(3, "C")]);
        t
    }

    #[test]
    fn editing_back_to_the_original_clears_the_draft() {
        let mut t = state();
        t.edit(1, EditField::Title, "A2".into());
        assert!(t.is_dirty(1));
        assert_eq!(t.form(&t.books[0]).title, "A2");
        t.edit(1, EditField::Title, "A".into());
        assert!(!t.is_dirty(1));
        assert_eq!(t.dirty_count(), 0);
    }

    #[test]
    fn clicking_a_column_sorts_then_flips() {
        let mut t = TableState::default();
        let b = |id, title: &str, series: Option<&str>, idx: Option<f32>| {
            let mut x = book(id, title);
            x.series_name = series.map(str::to_owned);
            x.series_index = idx;
            x
        };
        t.set_books(vec![
            b(1, "vol 10", Some("Zed"), Some(10.0)),
            b(2, "Vol 2", None, None),
            b(3, "vol 1", Some("alpha"), Some(1.0)),
        ]);
        let ids = |t: &TableState| t.books.iter().map(|b| b.id).collect::<Vec<_>>();
        assert_eq!(ids(&t), [1, 2, 3], "query order until a column is clicked");
        t.sort_by(Column::Title);
        assert_eq!(ids(&t), [3, 2, 1], "natural, case-insensitive");
        t.sort_by(Column::Title);
        assert_eq!(ids(&t), [1, 2, 3]);
        t.sort_by(Column::Series);
        assert_eq!(ids(&t), [3, 1, 2]);
        t.sort_by(Column::Series);
        assert_eq!(ids(&t), [1, 3, 2], "missing series stay last");
        t.sort_by(Column::Index);
        assert_eq!(ids(&t), [3, 1, 2]);
        // a reload keeps the sort
        t.set_books(vec![
            b(2, "Vol 2", None, None),
            b(3, "vol 1", Some("alpha"), Some(1.0)),
        ]);
        assert_eq!(ids(&t), [3, 2]);
    }

    #[test]
    fn columns_toggle_and_roundtrip_through_config() {
        let mut t = TableState::default();
        assert_eq!(t.visible, Column::DEFAULT);
        t.toggle_column(Column::Published);
        t.toggle_column(Column::Language);
        assert_eq!(t.visible.last(), Some(&Column::Published));
        assert!(t.show(Column::Language));
        t.sort_by(Column::Authors);
        t.toggle_column(Column::Authors);
        assert!(!t.show(Column::Authors));
        assert_eq!(t.sort, None, "hidden column no longer sorts");
        let mut u = TableState::default();
        u.set_visible_from_keys(&t.visible_keys());
        assert_eq!(u.visible, t.visible);
        u.set_visible_from_keys(&[]);
        assert_eq!(u.visible, Column::DEFAULT, "empty config means defaults");
    }

    #[test]
    fn last_column_cannot_be_hidden() {
        let mut t = TableState::default();
        for c in Column::ALL {
            t.toggle_column(c);
        }
        let _ = Column::ALL.map(|c| t.toggle_column(c));
        assert!(!t.visible.is_empty());
    }

    #[test]
    fn reload_keeps_drafts_of_remaining_rows() {
        let mut t = state();
        t.edit(1, EditField::Title, "X".into());
        t.edit(2, EditField::Title, "Y".into());
        t.set_books(vec![book(1, "A"), book(3, "C")]);
        assert!(t.is_dirty(1));
        assert!(!t.is_dirty(2));
        // stored value caught up with the draft (e.g. after a save + reload)
        t.set_books(vec![book(1, "X")]);
        assert_eq!(t.dirty_count(), 0);
    }

    #[test]
    fn update_for_all_sets_the_value_on_every_row() {
        let mut t = state();
        t.edit(2, EditField::Series, "Draft".into());
        t.open_fill(Column::Series);
        assert_eq!(t.fill.as_ref().map(|f| f.value.as_str()), Some(""));
        t.fill.as_mut().unwrap().value = "Saga".into();
        t.apply_fill();
        assert_eq!(t.fill, None);
        assert_eq!(t.dirty_count(), 3);
        assert!(t.books.iter().all(|b| t.form(b).series == "Saga"));

        // the dialog starts from the first row, and rows already holding the
        // value stay clean
        t.discard();
        t.open_fill(Column::Authors);
        assert_eq!(
            t.fill.as_ref().map(|f| f.value.as_str()),
            Some("Old Author")
        );
        t.apply_fill();
        assert_eq!(t.dirty_count(), 0);

        t.open_fill(Column::File);
        assert_eq!(t.fill, None, "the file name is not editable");
    }

    #[test]
    fn find_and_replace_changes_matching_cells_only() {
        let mut t = TableState::default();
        t.set_books(vec![
            book(1, "Vol. 1 - Start"),
            book(2, "Other"),
            book(3, "Vol. 2 - Vol. end"),
        ]);
        t.edit(2, EditField::Title, "Vol. 9 draft".into());
        t.open_fill(Column::Title);
        let fill = t.fill.as_mut().unwrap();
        fill.mode = FillMode::Replace;
        assert_eq!(t.fill_preview(5), None, "nothing to find");

        let fill = t.fill.as_mut().unwrap();
        fill.find = "Vol.".into();
        fill.replace = "Volume".into();
        let preview = t.fill_preview(2).unwrap();
        assert_eq!(preview.changed, 3, "drafts are searched too");
        assert_eq!(
            preview.examples,
            [
                ("Vol. 1 - Start".to_owned(), "Volume 1 - Start".to_owned()),
                ("Vol. 9 draft".to_owned(), "Volume 9 draft".to_owned()),
            ]
        );

        t.fill.as_mut().unwrap().find = "vol.".into();
        assert_eq!(t.fill_preview(5).unwrap().changed, 0, "case-sensitive");
        t.fill.as_mut().unwrap().find = "Vol.".into();
        t.apply_fill();
        let titles: Vec<String> = t.books.iter().map(|b| t.form(b).title).collect();
        assert_eq!(
            titles,
            [
                "Volume 1 - Start",
                "Volume 9 draft",
                "Volume 2 - Volume end"
            ]
        );
    }

    #[test]
    fn pending_edits_validate_titles() {
        let mut t = state();
        t.edit(2, EditField::Authors, "New A; New B".into());
        let edits = t.pending_edits().unwrap();
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].0, 2);
        assert_eq!(edits[0].1.authors, ["New A", "New B"]);
        t.edit(2, EditField::Title, "  ".into());
        assert!(t.pending_edits().unwrap_err().contains("2.epub"));
    }

    #[test]
    fn file_patterns_pick_a_part_of_the_name() {
        let name = "Eiichiro Oda - One Piece T01 (2000) [VF]";
        let take = |p: &str| FilePattern::new(p).and_then(|p| p.extract(name));
        assert_eq!(take("({})").as_deref(), Some("2000"));
        assert_eq!(take("[{}]").as_deref(), Some("VF"));
        assert_eq!(take("{} - ").as_deref(), Some("Eiichiro Oda"));
        assert_eq!(take("- {} T").as_deref(), Some("One Piece"));
        assert_eq!(take("T{} (").as_deref(), Some("01"));
        assert_eq!(take("- * T{} ").as_deref(), Some("01"), "* skips any text");
        assert_eq!(take("- {}").as_deref(), Some("One Piece T01 (2000) [VF]"));
        assert_eq!(take("<{}>"), None, "no match");
        assert_eq!(take("1.{}"), None, "the dot is not a regex");
        assert!(FilePattern::new("no marker").is_none());
        assert!(FilePattern::new("{} and {}").is_none());
    }

    #[test]
    fn taking_from_the_file_name_leaves_unmatched_rows_alone() {
        let mut t = TableState::default();
        let named = |id, name: &str| {
            let mut b = book(id, "T");
            b.path = PathBuf::from(format!("/lib/{name}.cbz"));
            b
        };
        t.set_books(vec![
            named(1, "One Piece T01 (2000) [VF]"),
            named(2, "One Piece T02 [VF]"),
            named(3, "One Piece T03 (2001)"),
        ]);
        t.open_fill(Column::Published);
        let fill = t.fill.as_mut().unwrap();
        fill.mode = FillMode::FromFile;
        fill.pattern = "no marker".into();
        assert_eq!(t.fill_preview(5), None, "invalid pattern");
        t.fill.as_mut().unwrap().pattern = "({})".into();
        let preview = t.fill_preview(1).unwrap();
        assert_eq!((preview.changed, preview.unmatched), (2, 1));
        assert_eq!(
            preview.examples,
            [("One Piece T01 (2000) [VF]".to_owned(), "2000".to_owned())]
        );
        t.apply_fill();
        let years: Vec<String> = t.books.iter().map(|b| t.form(b).published).collect();
        assert_eq!(years, ["2000", "", "2001"]);
    }

    #[test]
    fn keys_move_between_cells() {
        let mut t = state();
        t.visible = vec![Column::File, Column::Title, Column::Authors];
        let title = |row| (row, Column::Title);
        assert_eq!(t.neighbour(title(1), Step::Up), Some(title(0)));
        assert_eq!(t.neighbour(title(0), Step::Up), None);
        assert_eq!(t.neighbour(title(2), Step::Down), None);
        assert_eq!(
            t.neighbour(title(0), Step::Next),
            Some((0, Column::Authors))
        );
        assert_eq!(
            t.neighbour((0, Column::Authors), Step::Next),
            Some(title(1))
        );
        assert_eq!(t.neighbour((2, Column::Authors), Step::Next), None);
        assert_eq!(
            t.neighbour(title(1), Step::Previous),
            Some((0, Column::Authors))
        );
        assert_eq!(t.neighbour(title(0), Step::Previous), None);
        // the file name is not a cell
        assert_eq!(t.neighbour((0, Column::File), Step::Down), None);
    }

    #[test]
    fn a_focused_cell_is_found_from_its_widget_id() {
        let t = state();
        let id = cell_id(2, Column::Authors);
        assert_eq!(t.locate(&id, 0, 3), Some((1, Column::Authors)));
        assert_eq!(t.locate(&id, 2, 3), None, "outside of the rows built");
        assert_eq!(t.locate(&WidgetId::from("search"), 0, 3), None);
    }

    #[test]
    fn scrolling_reveals_the_focused_row() {
        let h = 10.0 * ROW_HEIGHT;
        assert_eq!(scroll_to_row(3, 0.0, h), None);
        assert_eq!(scroll_to_row(9, 0.0, h), None);
        assert_eq!(scroll_to_row(10, 0.0, h), Some(ROW_HEIGHT));
        assert_eq!(
            scroll_to_row(4, 5.0 * ROW_HEIGHT, h),
            Some(4.0 * ROW_HEIGHT)
        );
    }

    #[test]
    fn only_visible_rows_are_built() {
        let w = window(600.0, 40_000.0, 10_000);
        assert!(w.last - w.first < 40);
        let total = w.top_space + (w.last - w.first) as f32 * ROW_HEIGHT + w.bottom_space;
        assert!((total - 10_000.0 * ROW_HEIGHT).abs() < 0.5);
        assert_eq!(window(600.0, 0.0, 0).last, 0);
        assert_eq!(
            window(600.0, 0.0, 3),
            Window {
                first: 0,
                last: 3,
                top_space: 0.0,
                bottom_space: 0.0
            }
        );
    }
}
