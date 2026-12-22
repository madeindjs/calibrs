//! Opinionated file layout: move a book to the path its library's format
//! describes, e.g. `{series}/{authors} - {title} ({published}) [{language}]`.
//!
//! Placeholders: `{title} {authors} {series} {#} {series_index} {volume} {chapter}
//! {published}` (year) `{published_full} {language} {publisher}`. A placeholder
//! without a value disappears, along with the empty brackets and dangling
//! separators it leaves behind.

use crate::db::Db;
use crate::model::{Book, Id, LibraryKind};
use crate::{Error, Result};
use std::path::{Path, PathBuf};

/// Placeholders a format can use (`{#}` is the series index, as in the `#` column).
pub const PLACEHOLDERS: &[&str] = &[
    "title",
    "authors",
    "series",
    "#",
    "series_index",
    "volume",
    "chapter",
    "published",
    "published_full",
    "language",
    "publisher",
];

/// A ready-made format, offered before writing a custom one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preset {
    pub label: &'static str,
    pub format: &'static str,
}

const BOOK_PRESETS: &[Preset] = &[
    Preset {
        label: "By author",
        format: "{authors}/{title}",
    },
    Preset {
        label: "By author, then series",
        format: "{authors}/{series}/{#} - {title}",
    },
    Preset {
        label: "By series, detailed name",
        format: "{series}/{authors} - {title} ({published}) [{language}]",
    },
];

// Comics and manga keep one folder per series: that is how they are grouped.
const COMIC_PRESETS: &[Preset] = &[
    Preset {
        label: "Series folder",
        format: "{series}/{series} {#} - {title}",
    },
    Preset {
        label: "Series folder, with year",
        format: "{series}/{series} {#} - {title} ({published})",
    },
    Preset {
        label: "By publisher, then series",
        format: "{publisher}/{series}/{series} {#} - {title}",
    },
];

const MANGA_PRESETS: &[Preset] = &[
    Preset {
        label: "Series folder, volume number",
        format: "{series}/{series} {#}",
    },
    Preset {
        label: "Series folder, with title",
        format: "{series}/{series} {#} - {title}",
    },
    Preset {
        label: "Series folder, with year",
        format: "{series}/{series} {#} ({published})",
    },
];

/// Formats suggested for a type of library.
pub fn presets(kind: LibraryKind) -> &'static [Preset] {
    match kind {
        LibraryKind::Books => BOOK_PRESETS,
        LibraryKind::Comics => COMIC_PRESETS,
        LibraryKind::Manga => MANGA_PRESETS,
    }
}

const MAX_COMPONENT: usize = 200;

fn number(n: f32) -> String {
    if n.fract() == 0.0 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// Make a metadata value safe to use inside a file name.
fn clean_value(v: &str) -> String {
    v.chars()
        .filter(|c| !c.is_control() && !matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .map(|c| if matches!(c, '/' | '\\') { '-' } else { c })
        .collect::<String>()
        .trim()
        .to_string()
}

fn value(book: &Book, key: &str) -> String {
    let opt = |o: &Option<String>| o.as_deref().map(clean_value).unwrap_or_default();
    match key {
        "title" => clean_value(&book.title),
        "authors" => clean_value(&book.authors.join(", ")),
        "series" => opt(&book.series_name),
        "series_index" | "#" => book.series_index.map(number).unwrap_or_default(),
        "volume" => book.volume.map(number).unwrap_or_default(),
        "chapter" => book.chapter.map(number).unwrap_or_default(),
        "published" => book
            .published_at
            .as_deref()
            .map(|p| clean_value(p.split('-').next().unwrap_or(p)))
            .unwrap_or_default(),
        "published_full" => opt(&book.published_at),
        "language" => opt(&book.language),
        "publisher" => opt(&book.publisher),
        _ => String::new(),
    }
}

fn fill(segment: &str, book: &Book) -> String {
    let mut out = String::new();
    let mut rest = segment;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        match rest[start..].find('}') {
            Some(end) => {
                out.push_str(&value(book, &rest[start + 1..start + end]));
                rest = &rest[start + end + 1..];
            }
            None => {
                rest = &rest[start..];
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Remove what empty placeholders leave behind: empty brackets, repeated
/// spaces and separators at either end.
fn tidy(s: &str) -> String {
    let mut s = s.to_string();
    for empty in ["()", "[]"] {
        while s.contains(empty) {
            s = s.replace(empty, "");
        }
    }
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    s.trim_matches(|c: char| matches!(c, ' ' | '-' | '_' | ',' | '.'))
        .to_string()
}

fn truncate(s: &str) -> String {
    if s.len() <= MAX_COMPONENT {
        return s.to_string();
    }
    let mut end = MAX_COMPONENT;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].trim_end().to_string()
}

/// Relative path (with the file's extension) the format gives `book`.
/// Empty directory segments are skipped; an empty file name falls back to the
/// current file stem.
pub fn render(format: &str, book: &Book) -> PathBuf {
    let mut parts: Vec<String> = format
        .split('/')
        .map(|seg| truncate(&tidy(&fill(seg, book))))
        .filter(|s| !s.is_empty() && s != "." && s != "..")
        .collect();
    let ext = book.path.extension().and_then(|e| e.to_str());
    if parts.is_empty() {
        let stem = book
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Unknown");
        parts.push(stem.to_string());
    }
    if let (Some(last), Some(ext)) = (parts.last_mut(), ext) {
        last.push('.');
        last.push_str(ext);
    }
    parts.iter().collect()
}

/// `path` with its names in the form this system expects for the names we
/// make up (from metadata, or from a file name coming from elsewhere).
///
/// On macOS that is NFD, the form the Mac's SMB client lists names in: on an
/// SMB share, a file created under an NFC name ("é" as one character) is
/// stored as NFD, later lookups of the NFC name fail with ENOENT and renames
/// with EDEVERR ("Device error"). Elsewhere names are left as they are.
pub(crate) fn native_path(path: &Path) -> PathBuf {
    if !cfg!(target_vendor = "apple") {
        return path.to_path_buf();
    }
    use unicode_normalization::UnicodeNormalization;
    path.components()
        .map(|c| match c.as_os_str().to_str() {
            Some(s) => std::ffi::OsString::from(s.nfd().collect::<String>()),
            None => c.as_os_str().to_os_string(),
        })
        .collect()
}

fn same_file(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Copy the contents of `from` to a new file `to`. Unlike `std::fs::copy`,
/// permissions are not copied: network mounts such as GVFS refuse to set them
/// on an open file (EOPNOTSUPP). Flushed with [`crate::sync::sync_file`]: a
/// plain `sync_all` fails on SMB shares mounted by macOS (ENOTSUP).
///
/// Errors say which step failed and on which file ("flushing … to storage: …").
pub(crate) fn copy_file(from: &Path, to: &Path) -> std::io::Result<()> {
    let step = |what: &str, path: &Path| {
        let what = format!("{what} {}", path.display());
        move |e: std::io::Error| std::io::Error::new(e.kind(), format!("{what}: {e}"))
    };
    let started = std::time::Instant::now();
    let file = std::fs::File::open(from).map_err(step("opening", from))?;
    // Large reads and writes: each one is a round trip on a network mount.
    let mut src = std::io::BufReader::with_capacity(crate::metadata::IO_BUFFER, file);
    let mut dst = std::fs::File::create(to).map_err(step("creating", to))?;
    let bytes = std::io::copy(&mut src, &mut dst).map_err(step("copying to", to))?;
    let copied = started.elapsed();
    crate::sync::sync_file(&dst).map_err(step("flushing to storage", to))?;
    tracing::debug!(
        "copied {} ({:.1} MB) to {}: write {copied:.1?}, flush {:.1?}",
        from.display(),
        bytes as f64 / 1e6,
        to.display(),
        started.elapsed() - copied
    );
    Ok(())
}

/// Move `from` to `to`. Only a move across devices falls back to copy then
/// delete: any other rename failure (typically a file in use on an SMB share)
/// is reported as is. Deleting a file another handle has open on SMB does not
/// remove it: it lingers as a "delete pending" entry that is listed but can be
/// neither opened nor deleted until the server drops that handle.
fn move_file(from: &Path, to: &Path) -> Result<()> {
    match std::fs::rename(from, to) {
        Ok(()) => return Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {}
        Err(e) => return Err(e.into()),
    }
    copy_file(from, to)?;
    if let Err(e) = std::fs::remove_file(from) {
        let _ = std::fs::remove_file(to);
        return Err(e.into());
    }
    Ok(())
}

fn prune_empty_dirs(mut dir: &Path, root: &Path) {
    while dir != root && dir.starts_with(root) {
        if std::fs::remove_dir(dir).is_err() {
            break;
        }
        match dir.parent() {
            Some(p) => dir = p,
            None => break,
        }
    }
}

/// Move one book to the place its library's format says. Returns `false` when
/// the library has no format or the book is already in place. The book keeps
/// its id, so read status and edits survive.
pub fn move_book(db: &Db, id: Id) -> Result<bool> {
    let book = db.book(id)?;
    let lib = db.library(book.library_id)?;
    let Some(format) = lib.organize_format.as_deref() else {
        return Ok(false);
    };
    let target = lib.root_path.join(native_path(&render(format, &book)));
    if target == book.path {
        return Ok(false);
    }
    if !target.starts_with(&lib.root_path) {
        return Err(Error::Invalid {
            path: target,
            reason: "outside the library".into(),
        });
    }
    if target.exists() && !same_file(&target, &book.path) {
        return Err(Error::Invalid {
            path: target,
            reason: "a file already exists there".into(),
        });
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    move_file(&book.path, &target)?;
    tracing::info!(
        "moved book {id}: {} -> {}",
        book.path.display(),
        target.display()
    );
    let updated = crate::edit::file_state(&target)
        .and_then(|(mtime, size)| db.set_book_file(id, &target, book.format, mtime, size));
    if let Err(e) = updated {
        let _ = move_file(&target, &book.path);
        return Err(e);
    }
    if let Some(dir) = book.path.parent() {
        prune_empty_dirs(dir, &lib.root_path);
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Format, ReadStatus};

    fn book() -> Book {
        Book {
            id: 1,
            library_id: 1,
            series_id: None,
            series_name: Some("Dune".into()),
            path: PathBuf::from("/lib/x.epub"),
            format: Format::Epub,
            size: 0,
            mtime: 0,
            title: "Dune".into(),
            authors: vec!["Frank Herbert".into()],
            series_index: Some(1.0),
            volume: None,
            chapter: None,
            description: None,
            language: Some("en".into()),
            publisher: None,
            published_at: Some("1965-08-01".into()),
            page_count: None,
            cover_path: None,
            read_status: ReadStatus::default(),
            added_at: 0,
            meta_locked: false,
            epub_version: None,
            progress: None,
        }
    }

    const FMT: &str = "{series}/{authors} - {title} ({published}) [{language}]";

    #[test]
    fn renders_all_fields() {
        assert_eq!(
            render(FMT, &book()),
            PathBuf::from("Dune/Frank Herbert - Dune (1965) [en].epub")
        );
    }

    #[test]
    fn drops_missing_values() {
        let mut b = book();
        b.series_name = None;
        b.published_at = None;
        b.authors.clear();
        assert_eq!(render(FMT, &b), PathBuf::from("Dune [en].epub"));
    }

    #[test]
    fn sanitizes_values_and_cannot_escape() {
        let mut b = book();
        b.title = "Who? A/B: <test>".into();
        assert_eq!(render("../{title}", &b), PathBuf::from("Who A-B test.epub"));
    }

    #[test]
    fn empty_result_keeps_current_name() {
        let mut b = book();
        b.title.clear();
        assert_eq!(render("{title}", &b), PathBuf::from("x.epub"));
    }

    #[test]
    fn presets_tidy_missing_values() {
        let mut b = book();
        b.series_index = None;
        b.publisher = None;
        assert_eq!(
            render(COMIC_PRESETS[2].format, &b),
            PathBuf::from("Dune/Dune - Dune.epub")
        );
        b.series_name = None;
        assert_eq!(
            render(BOOK_PRESETS[1].format, &b),
            PathBuf::from("Frank Herbert/Dune.epub")
        );
    }

    #[test]
    fn native_names() {
        let path = Path::new("Brume/La Forêt.epub");
        let native = native_path(path);
        if cfg!(target_vendor = "apple") {
            assert_eq!(native, PathBuf::from("Brume/La Fore\u{302}t.epub"));
        } else {
            assert_eq!(native, path);
        }
        let abs = Path::new("/lib/x.epub");
        assert_eq!(native_path(abs), abs);
    }

    #[test]
    fn truncates_long_names() {
        let mut b = book();
        b.title = "é".repeat(300);
        let p = render("{title}", &b);
        assert!(p.to_str().unwrap().len() <= MAX_COMPONENT + 5);
    }
}
