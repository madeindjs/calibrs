//! Detection of e-readers connected over USB mass storage.
//!
//! A connected Kobo is mounted as a regular volume containing a `.kobo`
//! directory. Detection only looks at mounted volumes, so it needs no USB access.

use crate::metadata;
use crate::model::Format;
use crate::thumbs;
use rayon::prelude::*;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Kobo,
}

impl DeviceKind {
    pub fn label(self) -> &'static str {
        match self {
            DeviceKind::Kobo => "Kobo",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub kind: DeviceKind,
    /// Where the device is mounted.
    pub mount: PathBuf,
    /// Number of book files on the device; `None` until counted.
    pub book_count: Option<usize>,
}

/// A book file found on a device.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceBook {
    pub path: PathBuf,
    pub title: String,
    pub authors: Vec<String>,
    pub format: Format,
    pub size: u64,
    /// Modification time (seconds since the epoch).
    pub mtime: i64,
    /// Cached cover thumbnail.
    pub cover: Option<PathBuf>,
}

fn book_files(mount: &Path) -> impl Iterator<Item = (PathBuf, Format)> {
    walkdir::WalkDir::new(mount)
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !e.file_name().to_string_lossy().starts_with('.'))
        .flatten()
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| Format::from_path(e.path()).map(|f| (e.into_path(), f)))
}

/// List the books stored on a device, reading their metadata from the files.
/// Cover thumbnails go to `covers_dir`, the same cache as the libraries.
pub fn list_books(mount: &Path, covers_dir: &Path) -> Vec<DeviceBook> {
    let files: Vec<_> = book_files(mount).collect();
    let mut books: Vec<DeviceBook> = files
        .into_par_iter()
        .map(|(path, format)| {
            let fs_meta = std::fs::metadata(&path).ok();
            let size = fs_meta.as_ref().map_or(0, |m| m.len());
            let mtime = fs_meta
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs() as i64);
            let extracted = metadata::extract(&path).unwrap_or_default();
            let thumb = thumbs::thumbnail_path(covers_dir, &path, mtime);
            let cover = if thumb.is_file() {
                Some(thumb)
            } else {
                extracted
                    .cover
                    .and_then(|bytes| thumbs::write_thumbnail(&bytes, &thumb).ok())
                    .map(|()| thumb)
            };
            let meta = extracted.meta;
            let title = meta
                .title
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| {
                    path.file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default()
                });
            DeviceBook {
                path,
                title,
                authors: meta.authors,
                format,
                size,
                mtime,
                cover,
            }
        })
        .collect();
    books.sort_by(|a, b| natord::compare_ignore_case(&a.title, &b.title));
    books
}

/// Key identifying "the same book" across files: a library copy and the copy
/// sent to a device may differ in name and format (EPUB vs KEPUB), so compare
/// the title and first author, ignoring case and punctuation.
pub fn match_key(title: &str, authors: &[String]) -> String {
    fn norm(s: &str) -> String {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    }
    format!(
        "{}|{}",
        norm(title),
        authors.first().map_or(String::new(), |a| norm(a))
    )
}

/// Count the book files stored on a device, ignoring hidden folders (`.kobo`, ...).
pub fn count_books(mount: &Path) -> usize {
    book_files(mount).count()
}

/// Directories whose children are mounted volumes.
fn volume_roots() -> Vec<PathBuf> {
    let mut roots = vec![
        PathBuf::from("/Volumes"),
        PathBuf::from("/media"),
        PathBuf::from("/mnt"),
    ];
    for var in ["USER", "USERNAME"] {
        if let Ok(user) = std::env::var(var) {
            roots.push(Path::new("/run/media").join(&user));
            roots.push(Path::new("/media").join(&user));
        }
    }
    if cfg!(windows) {
        roots.extend(('D'..='Z').map(|c| PathBuf::from(format!("{c}:\\"))));
    }
    roots
}

/// Identify the device mounted at `mount`, if it is a supported one.
pub fn identify(mount: &Path) -> Option<Device> {
    let kobo = mount.join(".kobo");
    (kobo.join("KoboReader.sqlite").is_file() || kobo.join("version").is_file()).then(|| Device {
        kind: DeviceKind::Kobo,
        mount: mount.to_owned(),
        book_count: None,
    })
}

/// Detect devices among the volumes found directly under `roots`
/// (and the roots themselves, for Windows drive letters).
pub fn detect_in(roots: &[PathBuf]) -> Vec<Device> {
    let mut found: Vec<Device> = Vec::new();
    let mut push = |d: Option<Device>| {
        if let Some(d) = d
            && !found.iter().any(|f| f.mount == d.mount)
        {
            found.push(d);
        }
    };
    for root in roots {
        push(identify(root));
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            push(identify(&entry.path()));
        }
    }
    found.sort_by(|a, b| a.mount.cmp(&b.mount));
    found
}

/// Detect devices connected to this machine.
pub fn detect() -> Vec<Device> {
    detect_in(&volume_roots())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_kobo_volume() {
        let dir = tempfile::tempdir().unwrap();
        let kobo = dir.path().join("KOBOeReader");
        std::fs::create_dir_all(kobo.join(".kobo")).unwrap();
        std::fs::write(kobo.join(".kobo/version"), "N1,3.0,4.0").unwrap();
        std::fs::create_dir_all(dir.path().join("USB STICK")).unwrap();

        let devices = detect_in(&[dir.path().to_owned()]);
        assert_eq!(
            devices,
            vec![Device {
                kind: DeviceKind::Kobo,
                mount: kobo,
                book_count: None
            }]
        );
    }

    #[test]
    fn counts_books_outside_hidden_folders() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".kobo/kepub")).unwrap();
        std::fs::create_dir_all(dir.path().join("Author")).unwrap();
        std::fs::write(dir.path().join(".kobo/kepub/hidden.epub"), "").unwrap();
        std::fs::write(dir.path().join("a.kepub.epub"), "").unwrap();
        std::fs::write(dir.path().join("Author/b.CBZ"), "").unwrap();
        std::fs::write(dir.path().join("notes.txt"), "").unwrap();
        assert_eq!(count_books(dir.path()), 2);
    }

    #[test]
    fn lists_books_with_fallback_title() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Some Book.pdf"), "not a pdf").unwrap();
        let books = list_books(dir.path(), &dir.path().join(".covers"));
        assert_eq!(books.len(), 1);
        assert_eq!(books[0].title, "Some Book");
        assert_eq!(books[0].format, Format::Pdf);
    }

    #[test]
    fn match_key_ignores_case_and_punctuation() {
        let a = match_key("Dune: Messiah", &["Frank Herbert".into()]);
        let b = match_key("dune messiah", &["frank  herbert".into(), "Other".into()]);
        assert_eq!(a, b);
        assert_ne!(a, match_key("Dune", &["Frank Herbert".into()]));
    }

    #[test]
    fn no_device_when_nothing_mounted() {
        assert!(detect_in(&[PathBuf::from("/nonexistent-calibrs")]).is_empty());
    }
}
