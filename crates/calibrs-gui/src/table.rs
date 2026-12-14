//! State of the batch metadata table: the books shown, the pending (unsaved)
//! cell edits, the selection and the bulk form. Pure logic, no widgets.

use crate::app::{EditField, EditForm};
use calibrs_core::model::{Book, BookEdit, Id};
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
    pub selected: HashSet<Id>,
    pub bulk_series: String,
    pub bulk_authors: String,
    pub saving: bool,
}

impl Default for TableState {
    fn default() -> Self {
        TableState {
            books: Vec::new(),
            drafts: HashMap::new(),
            selected: HashSet::new(),
            bulk_series: String::new(),
            bulk_authors: String::new(),
            saving: false,
            sort: None,
            visible: Column::DEFAULT.to_vec(),
            columns_open: false,
        }
    }
}

impl TableState {
    /// Replace the rows (after a query), keeping drafts and selection of the
    /// rows that are still there.
    pub fn set_books(&mut self, books: Vec<Book>) {
        let ids: HashSet<Id> = books.iter().map(|b| b.id).collect();
        self.drafts.retain(|id, _| ids.contains(id));
        self.selected.retain(|id| ids.contains(id));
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

    pub fn toggle(&mut self, id: Id) {
        if !self.selected.remove(&id) {
            self.selected.insert(id);
        }
    }

    pub fn all_selected(&self) -> bool {
        !self.books.is_empty() && self.selected.len() == self.books.len()
    }

    pub fn select_all(&mut self, on: bool) {
        self.selected = if on {
            self.books.iter().map(|b| b.id).collect()
        } else {
            HashSet::new()
        };
    }

    /// Copy the bulk series / authors into every selected row. Empty bulk
    /// fields leave the column alone.
    pub fn apply_bulk(&mut self) {
        let series = self.bulk_series.trim().to_owned();
        let authors = self.bulk_authors.trim().to_owned();
        let ids: Vec<Id> = self
            .books
            .iter()
            .map(|b| b.id)
            .filter(|id| self.selected.contains(id))
            .collect();
        for id in ids {
            self.update_draft(id, |f| {
                if !series.is_empty() {
                    f.series = series.clone();
                }
                if !authors.is_empty() {
                    f.authors = authors.clone();
                }
            });
        }
    }

    pub fn discard(&mut self) {
        self.drafts.clear();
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

pub const ROW_HEIGHT: f32 = 42.0;
const BUFFER_ROWS: usize = 4;

#[derive(Debug, PartialEq)]
pub struct Window {
    pub first: usize,
    /// Exclusive.
    pub last: usize,
    pub top_space: f32,
            epub_version: None,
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
    fn bulk_applies_to_selected_rows_only() {
        let mut t = state();
        t.toggle(1);
        t.toggle(3);
        t.bulk_series = " Saga ".into();
        t.apply_bulk();
        assert_eq!(t.form(&t.books[0]).series, "Saga");
        assert_eq!(t.form(&t.books[1]).series, "");
        assert_eq!(t.form(&t.books[2]).series, "Saga");
        // authors untouched because the bulk field is empty
        assert_eq!(t.form(&t.books[0]).authors, "Old Author");
        assert_eq!(t.dirty_count(), 2);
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
    fn select_all_and_toggle() {
        let mut t = state();
        t.select_all(true);
        assert!(t.all_selected());
        t.toggle(2);
        assert!(!t.all_selected());
        t.select_all(false);
        assert!(t.selected.is_empty());
    }

    #[test]
    fn reload_keeps_drafts_of_remaining_rows() {
        let mut t = state();
        t.edit(1, EditField::Title, "X".into());
        t.edit(2, EditField::Title, "Y".into());
        t.toggle(2);
        t.set_books(vec![book(1, "A"), book(3, "C")]);
        assert!(t.is_dirty(1));
        assert!(!t.is_dirty(2));
        assert!(t.selected.is_empty());
        // stored value caught up with the draft (e.g. after a save + reload)
        t.set_books(vec![book(1, "X")]);
        assert_eq!(t.dirty_count(), 0);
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
