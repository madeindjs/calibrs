//! Import files from elsewhere into a library: they are copied into its folder,
//! scanned, then moved where the library's format says.

use crate::db::{BookQuery, Db};
use crate::model::{Format, Library, Scope};
use crate::scan::{self, ScanEvent, ScanSummary};
use crate::{Error, Result, organize};
use std::path::{Path, PathBuf};

/// Copy each file into the root of `library`, then scan it and organize the
/// imported books. Files that cannot be copied are reported in the summary's
/// `failed` list; the others are imported anyway. `on_event` receives the
/// events of the scan, `Finished` once the files are organized.
pub fn import_files(
    db: &Db,
    library: &Library,
    covers_dir: &Path,
    files: &[PathBuf],
    on_event: impl Fn(ScanEvent) + Sync,
) -> Result<ScanSummary> {
    if !library.root_path.is_dir() {
        return Err(Error::Invalid {
            path: library.root_path.clone(),
            reason: "library folder not reachable".into(),
        });
    }
    let started = std::time::Instant::now();
    tracing::info!(
        "importing {} file(s) into “{}” ({})",
        files.len(),
        library.name,
        library.root_path.display()
    );
    let library_id = library.id;
    let mut failed = Vec::new();
    let mut imported = Vec::new();
    for (done, file) in files.iter().enumerate() {
        on_event(ScanEvent::Copying {
            library_id,
            done,
            total: files.len(),
            name: file
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        });
        let copy_started = std::time::Instant::now();
        match copy_into(&library.root_path, file) {
            Ok(dest) => {
                tracing::info!(
                    "imported {} as {} in {:.1?}",
                    file.display(),
                    dest.display(),
                    copy_started.elapsed()
                );
                imported.push(dest);
            }
            Err(e) => {
                tracing::warn!("importing {}: {e}", file.display());
                failed.push((file.clone(), e.to_string()));
            }
        }
    }
    let mut summary = scan::scan_library(db, library, covers_dir, |e| {
        if !matches!(e, ScanEvent::Finished(_)) {
            on_event(e)
        }
    })?;
    if library.organize_format.is_some() {
        let books = db.books(&BookQuery {
            scope: Scope::Library(library.id),
            ..Default::default()
        })?;
        let to_move: Vec<_> = books
            .iter()
            .filter(|b| imported.contains(&b.path))
            .collect();
        for (done, book) in to_move.iter().enumerate() {
            on_event(ScanEvent::Organizing {
                library_id,
                done,
                total: to_move.len(),
            });
            if let Err(e) = organize::move_book(db, book.id) {
                tracing::warn!("organizing {}: {e}", book.path.display());
                failed.push((book.path.clone(), e.to_string()));
            }
        }
    }
    tracing::info!(
        "imported {} of {} file(s) into “{}” in {:.1?}",
        imported.len(),
        files.len(),
        library.name,
        started.elapsed()
    );
    summary.failed.extend(failed);
    on_event(ScanEvent::Finished(summary.clone()));
    Ok(summary)
}

/// Copy `file` into `root` under a free name, and return where it went. A file
/// already inside `root` is left where it is.
fn copy_into(root: &Path, file: &Path) -> Result<PathBuf> {
    if Format::from_path(file).is_none() {
        return Err(Error::Unsupported(file.to_path_buf()));
    }
    if let (Ok(f), Ok(r)) = (file.canonicalize(), root.canonicalize())
        && f.starts_with(&r)
    {
        return Ok(root.join(f.strip_prefix(&r).unwrap_or(&f)));
    }
    let name = file
        .file_name()
        .map(|n| organize::native_path(Path::new(n)))
        .ok_or_else(|| Error::Unsupported(file.to_path_buf()))?;
    let dest = free_path(&root.join(&name));
    // The hidden partial copy is ignored by scans until it is renamed.
    let partial = root.join(format!(".{}.part", name.to_string_lossy()));
    let copied = organize::copy_file(file, &partial).and_then(|()| {
        if dest.exists() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "a file appeared at the destination",
            ));
        }
        std::fs::rename(&partial, &dest).map_err(|e| {
            std::io::Error::new(
                e.kind(),
                format!("renaming {} to {}: {e}", partial.display(), dest.display()),
            )
        })
    });
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&partial);
        return Err(e.into());
    }
    Ok(dest)
}

/// `path`, or `name (2).ext`, `name (3).ext`… if it is taken.
fn free_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path.extension().map(|e| e.to_string_lossy());
    (2..)
        .map(|n| {
            let name = match &ext {
                Some(ext) => format!("{stem} ({n}).{ext}"),
                None => format!("{stem} ({n})"),
            };
            path.with_file_name(name)
        })
        .find(|p| !p.exists())
        .expect("some name is free")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_under_a_free_name() {
        let src = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let file = src.path().join("book.pdf");
        std::fs::write(&file, b"one").unwrap();
        std::fs::write(root.path().join("book.pdf"), b"taken").unwrap();

        let dest = copy_into(root.path(), &file).unwrap();
        assert_eq!(dest, root.path().join("book (2).pdf"));
        assert_eq!(std::fs::read(&dest).unwrap(), b"one");
        assert!(file.exists(), "the source is kept");
        assert_eq!(
            std::fs::read_dir(root.path()).unwrap().count(),
            2,
            "no partial file left"
        );
    }

    #[test]
    fn leaves_files_already_in_the_library() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("sub")).unwrap();
        let file = root.path().join("sub/book.epub");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(copy_into(root.path(), &file).unwrap(), file);
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[test]
    fn refuses_unsupported_files() {
        let root = tempfile::tempdir().unwrap();
        assert!(copy_into(root.path(), Path::new("/tmp/notes.txt")).is_err());
    }

    #[test]
    fn imports_and_scans() {
        let src = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let covers = tempfile::tempdir().unwrap();
        let file = src.path().join("book.pdf");
        std::fs::write(&file, b"not really a pdf").unwrap();
        let db = Db::open_in_memory().unwrap();
        let id = db
            .add_library("L", root.path(), crate::model::LibraryKind::Books)
            .unwrap();
        let library = db.library(id).unwrap();

        let summary = import_files(&db, &library, covers.path(), &[file], |_| {}).unwrap();
        assert_eq!(summary.added, 1);
        assert!(root.path().join("book.pdf").exists());
    }
}
