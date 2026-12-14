//! State of the batch metadata table: the books shown, the pending (unsaved)
//! cell edits, the selection and the bulk form. Pure logic, no widgets.

use crate::app::{EditField, EditForm};
use calibrs_core::model::{Book, BookEdit, Id};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub struct TableState {
    pub books: Vec<Book>,
    /// Edited rows only; a row whose draft equals the stored values is removed.
    pub drafts: HashMap<Id, EditForm>,
    pub selected: HashSet<Id>,
    pub bulk_series: String,
    pub bulk_authors: String,
    pub saving: bool,
}

impl TableState {
    /// Replace the rows (after a query), keeping drafts and selection of the
    /// rows that are still there.
    pub fn set_books(&mut self, books: Vec<Book>) {
        let ids: HashSet<Id> = books.iter().map(|b| b.id).collect();
        self.drafts.retain(|id, _| ids.contains(id));
        self.selected.retain(|id| ids.contains(id));
        self.books = books;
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
