//! Batch metadata edits: write into the files, then mirror into the database.

use crate::Result;
use crate::db::Db;
use crate::metadata::epub_upgrade::upgrade_epub;
use crate::metadata::epub_write::write_epub_meta;
use crate::model::{BookEdit, Format, Id};
use std::path::Path;
use std::time::UNIX_EPOCH;

fn file_state(path: &Path) -> Result<(i64, i64)> {
    let md = std::fs::metadata(path)?;
    let mtime = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64);
    Ok((mtime, md.len() as i64))
}

/// Save one book: EPUB files are rewritten first, so a failing file leaves the
/// database untouched. Other formats are only stored in the database.
pub fn save_book(db: &Db, id: Id, edit: &BookEdit) -> Result<()> {
    let book = db.book(id)?;
    if book.format == Format::Epub && write_epub_meta(&book.path, edit)? {
        let (mtime, size) = file_state(&book.path)?;
        db.edit_book(id, edit)?;
        return db.refresh_file_state(id, mtime, size);
    }
    db.edit_book(id, edit)
}

/// Save many books. Each one succeeds or fails on its own.
pub fn save_batch(db: &Db, edits: &[(Id, BookEdit)]) -> Vec<(Id, Result<()>)> {
    edits
        .iter()
        .map(|(id, edit)| (*id, save_book(db, *id, edit)))
        .collect()
}

/// Upgrade one EPUB to EPUB 3. Returns `false` when it needed no change
/// (already EPUB 3, or not an EPUB).
pub fn upgrade_book(db: &Db, id: Id) -> Result<bool> {
    let book = db.book(id)?;
    if book.format != Format::Epub || !upgrade_epub(&book.path)? {
        return Ok(false);
    }
    let (mtime, size) = file_state(&book.path)?;
    db.refresh_file_state(id, mtime, size)?;
    db.set_epub_version(id, "3.0")?;
    Ok(true)
}

/// Upgrade many books. Each one succeeds or fails on its own.
pub fn upgrade_batch(db: &Db, ids: &[Id]) -> Vec<(Id, Result<bool>)> {
    ids.iter().map(|id| (*id, upgrade_book(db, *id))).collect()
}
