//! Incremental library scanner.

pub mod watcher;

use crate::Result;
use crate::db::{Db, NewBook};
use crate::model::{Format, Library};
use crate::{metadata, series, thumbs};
use rayon::prelude::*;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, PartialEq)]
pub enum ScanEvent {
    Started {
        library_id: i64,
        total: usize,
    },
    Progress {
        library_id: i64,
        done: usize,
        total: usize,
    },
    Finished(ScanSummary),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScanSummary {
    pub library_id: i64,
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    /// Files that could not be read (they are still listed, with a file name title).
    pub failed: Vec<(PathBuf, String)>,
    /// The library root was not reachable: nothing was changed.
    pub offline: bool,
}

struct FoundFile {
    path: PathBuf,
    format: Format,
    mtime: i64,
    size: i64,
}

fn is_hidden(entry: &walkdir::DirEntry) -> bool {
    entry.depth() > 0 && entry.file_name().to_string_lossy().starts_with('.')
}

/// List supported book files below `root`.
fn walk(root: &Path) -> Vec<FoundFile> {
    walkdir::WalkDir::new(root)
        .follow_links(true)
        .into_iter()
        .filter_entry(|e| !is_hidden(e))
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| {
            let format = Format::from_path(e.path())?;
            let md = e.metadata().ok()?;
            let mtime = md
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs() as i64);
            Some(FoundFile {
                path: e.into_path(),
                format,
                mtime,
                size: md.len() as i64,
            })
        })
        .collect()
}

/// What a folder would bring as a new library.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FolderPreview {
    /// Number of supported files, per format (formats without files are left out).
    pub counts: Vec<(Format, usize)>,
    /// Thumbnails of the first covers found, saved where the scan will look for them.
    pub covers: Vec<PathBuf>,
}

impl FolderPreview {
    pub fn total(&self) -> usize {
        self.counts.iter().map(|(_, n)| n).sum()
    }
}

/// Count the book files below `root` and extract up to `max_covers` covers,
/// reading at most a few files so a large folder answers quickly.
pub fn preview_folder(root: &Path, covers_dir: &Path, max_covers: usize) -> FolderPreview {
    let mut found = walk(root);
    found.sort_by(|a, b| a.path.cmp(&b.path));
    let counts = Format::ALL
        .iter()
        .map(|&format| (format, found.iter().filter(|f| f.format == format).count()))
        .filter(|(_, n)| *n > 0)
        .collect();
    let covers = found
        .iter()
        .take(max_covers * 4)
        .filter_map(|f| {
            let dest = thumbs::thumbnail_path(covers_dir, &f.path, f.mtime);
            if dest.is_file() {
                return Some(dest);
            }
            let bytes = metadata::extract(&f.path).ok()?.cover?;
            thumbs::write_thumbnail(&bytes, &dest).ok()?;
            Some(dest)
        })
        .take(max_covers)
        .collect();
    FolderPreview { counts, covers }
}

/// Read one file into a `NewBook`. Never fails: unreadable files are still
/// listed (title from the file name) and the error is returned alongside.
fn process(library: &Library, covers_dir: &Path, f: &FoundFile) -> (NewBook, Option<String>) {
    let (extracted, error) = match metadata::extract(&f.path) {
        Ok(ex) => (ex, None),
        Err(e) => (metadata::Extracted::default(), Some(e.to_string())),
    };
    let resolved = series::resolve(library.kind, &library.root_path, &f.path, extracted.meta);
    let cover_path = extracted.cover.and_then(|bytes| {
        let dest = thumbs::thumbnail_path(covers_dir, &f.path, f.mtime);
        match thumbs::write_thumbnail(&bytes, &dest) {
            Ok(()) => Some(dest),
            Err(e) => {
                tracing::warn!("cover of {}: {e}", f.path.display());
                None
            }
        }
    });
    let book = NewBook {
        library_id: library.id,
        path: f.path.clone(),
        format: Some(f.format),
        size: f.size,
        mtime: f.mtime,
        title: resolved.title,
        series: resolved.series,
        meta: resolved.meta,
        cover_path,
    };
    (book, error)
}

/// Scan a library: new and modified files are (re)read in parallel, then all
/// changes are written in a single transaction.
pub fn scan_library(
    db: &Db,
    library: &Library,
    covers_dir: &Path,
    on_event: impl Fn(ScanEvent) + Sync,
) -> Result<ScanSummary> {
    let library_id = library.id;
    let mut summary = ScanSummary {
        library_id,
        ..Default::default()
    };

    if !library.root_path.is_dir() {
        tracing::warn!("library root {} is offline", library.root_path.display());
        summary.offline = true;
        on_event(ScanEvent::Finished(summary.clone()));
        return Ok(summary);
    }

    let known = db.file_states(library_id)?;
    let found = walk(&library.root_path);
    let found_paths: HashSet<&Path> = found.iter().map(|f| f.path.as_path()).collect();
    let changed: Vec<&FoundFile> = found
        .iter()
        .filter(|f| known.get(&f.path) != Some(&(f.mtime, f.size)))
        .collect();
    let removed: Vec<&PathBuf> = known
        .keys()
        .filter(|p| !found_paths.contains(p.as_path()))
        .collect();

    let total = changed.len();
    on_event(ScanEvent::Started { library_id, total });
    let done = AtomicUsize::new(0);
    let processed: Vec<(NewBook, Option<String>)> = changed
        .par_iter()
        .map(|f| {
            let r = process(library, covers_dir, f);
            let done = done.fetch_add(1, Ordering::Relaxed) + 1;
            on_event(ScanEvent::Progress {
                library_id,
                done,
                total,
            });
            r
        })
        .collect();

    db.transaction(|db| {
        for (book, error) in &processed {
            db.upsert_book(book)?;
            if known.contains_key(&book.path) {
                summary.updated += 1;
            } else {
                summary.added += 1;
            }
            if let Some(e) = error {
                summary.failed.push((book.path.clone(), e.clone()));
            }
        }
        for path in &removed {
            db.delete_book_by_path(path)?;
        }
        summary.removed = removed.len();
        db.prune()?;
        db.mark_scanned(library_id)
    })?;

    on_event(ScanEvent::Finished(summary.clone()));
    Ok(summary)
}
