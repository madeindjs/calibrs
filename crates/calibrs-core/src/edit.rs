//! Batch metadata edits: write into the files, then mirror into the database.

use crate::Result;
use crate::db::Db;
use crate::metadata::comic_write::write_cbz_meta;
use crate::metadata::epub_cover::write_epub_cover;
use crate::metadata::epub_upgrade::upgrade_epub;
use crate::metadata::epub_write::write_epub_meta;
use crate::model::{BookEdit, Format, Id};
use crate::thumbs;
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

/// Save one book: EPUB and CBZ files are rewritten first, so a failing file
/// leaves the database untouched. Other formats are only stored in the database.
pub fn save_book(db: &Db, id: Id, edit: &BookEdit) -> Result<()> {
    let book = db.book(id)?;
    let rewritten = match book.format {
        Format::Epub => write_epub_meta(&book.path, edit)?,
        Format::Cbz => write_cbz_meta(&book.path, edit)?,
        _ => false,
    };
    if rewritten {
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

/// Replace the cover of an EPUB with the image in `bytes`, then refresh its
/// thumbnail. Returns the new thumbnail path.
pub fn set_cover(db: &Db, id: Id, covers_dir: &Path, bytes: &[u8]) -> Result<std::path::PathBuf> {
    let book = db.book(id)?;
    if book.format != Format::Epub {
        return Err(crate::Error::Unsupported(book.path));
    }
    write_epub_cover(&book.path, bytes)?;
    let (mtime, size) = file_state(&book.path)?;
    let thumb = thumbs::thumbnail_path(covers_dir, &book.path, mtime);
    thumbs::write_thumbnail(bytes, &thumb)?;
    db.refresh_file_state(id, mtime, size)?;
    db.set_cover_path(id, &thumb)?;
    Ok(thumb)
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
