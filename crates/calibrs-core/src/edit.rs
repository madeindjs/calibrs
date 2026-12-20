//! Batch metadata edits: write into the files, then mirror into the database.

use crate::Result;
use crate::db::{BookQuery, Db};
use crate::metadata::comic_convert::convert_cbr;
use crate::metadata::comic_write::write_cbz_meta;
use crate::metadata::epub_cover::write_epub_cover;
use crate::metadata::epub_upgrade::upgrade_epub;
use crate::metadata::epub_write::write_epub_meta;
use crate::metadata::pdf_write::write_pdf_meta;
use crate::model::{BookEdit, Format, Id};
use crate::organize;
use crate::thumbs;
use std::path::Path;
use std::time::{Instant, UNIX_EPOCH};

pub(crate) fn file_state(path: &Path) -> Result<(i64, i64)> {
    let md = std::fs::metadata(path)?;
    let mtime = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64);
    Ok((mtime, md.len() as i64))
}

/// Save one book: CBR files are converted to CBZ, EPUB and CBZ files are rewritten first, so a failing file
/// leaves the database untouched. Other formats are only stored in the database.
pub fn save_book(db: &Db, id: Id, edit: &BookEdit) -> Result<()> {
    // CBR cannot be written: convert it to CBZ so the metadata lives in the file.
    let started = Instant::now();
    convert_book(db, id)?;
    let book = db.book(id)?;
    let size = std::fs::metadata(&book.path).map_or(0, |m| m.len());
    tracing::info!(
        "saving book {id}: {} ({:.1} MB)",
        book.path.display(),
        size as f64 / 1e6
    );
    let rewritten = match book.format {
        Format::Epub => write_epub_meta(&book.path, edit)?,
        Format::Cbz => write_cbz_meta(&book.path, edit)?,
        Format::Pdf => write_pdf_meta(&book.path, edit)?,
        _ => false,
    };
    if rewritten {
        let (mtime, size) = file_state(&book.path)?;
        db.edit_book(id, edit)?;
        db.refresh_file_state(id, mtime, size)?;
    } else {
        db.edit_book(id, edit)?;
    }
    // The metadata is saved; failing to move the file must not undo that.
    if let Err(e) = organize::move_book(db, id) {
        tracing::warn!("organizing book {id}: {e}");
    }
    tracing::info!(
        "saved book {id} in {:.1?}{}",
        started.elapsed(),
        if rewritten {
            ""
        } else {
            " (file already up to date)"
        }
    );
    Ok(())
}

/// Move every book of a library to where its format says. Each one succeeds
/// or fails on its own.
pub fn organize_library(db: &Db, library_id: Id) -> Result<Vec<(Id, Result<bool>)>> {
    let books = db.books(&BookQuery {
        scope: crate::model::Scope::Library(library_id),
        ..Default::default()
    })?;
    Ok(books
        .iter()
        .map(|b| (b.id, organize::move_book(db, b.id)))
        .collect())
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

/// Convert one CBR into a CBZ (the only comic format we can write metadata
/// into). The book keeps its id; the CBR is deleted once the database points
/// at the CBZ. Returns `false` when the book is not a CBR.
pub fn convert_book(db: &Db, id: Id) -> Result<bool> {
    let book = db.book(id)?;
    if book.format != Format::Cbr {
        return Ok(false);
    }
    let target = convert_cbr(&book.path)?;
    let moved = file_state(&target)
        .and_then(|(mtime, size)| db.set_book_file(id, &target, Format::Cbz, mtime, size));
    if let Err(e) = moved {
        let _ = std::fs::remove_file(&target);
        return Err(e);
    }
    if let Err(e) = std::fs::remove_file(&book.path) {
        tracing::warn!("removing {}: {e}", book.path.display());
    }
    Ok(true)
}

/// Convert many books. Each one succeeds or fails on its own.
pub fn convert_batch(db: &Db, ids: &[Id]) -> Vec<(Id, Result<bool>)> {
    ids.iter().map(|id| (*id, convert_book(db, *id))).collect()
}
