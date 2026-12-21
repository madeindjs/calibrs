//! Domain types shared by the database, scanner and GUI.

use std::fmt;
use std::path::{Path, PathBuf};

pub type Id = i64;

macro_rules! str_enum {
    ($name:ident { $($variant:ident => $s:literal),+ $(,)? }) => {
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];
            pub fn as_str(self) -> &'static str {
                match self { $($name::$variant => $s),+ }
            }
            pub fn parse(s: &str) -> Option<Self> {
                match s { $($s => Some($name::$variant),)+ _ => None }
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.label())
            }
        }
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LibraryKind {
    #[default]
    Books,
    Comics,
    Manga,
}
str_enum!(LibraryKind { Books => "books", Comics => "comics", Manga => "manga" });

impl LibraryKind {
    pub fn label(self) -> &'static str {
        match self {
            LibraryKind::Books => "Books",
            LibraryKind::Comics => "Comics",
            LibraryKind::Manga => "Manga",
        }
    }
    /// Comics and manga are organized by folders: a folder is a series.
    pub fn folder_is_series(self) -> bool {
        !matches!(self, LibraryKind::Books)
    }
}

/// Which libraries a listing covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Scope {
    /// Every library, hidden ones included.
    #[default]
    All,
    /// Every library that is not hidden: what the combined views show.
    Shown,
    /// Every library of one type (books, comics or manga) that is not hidden.
    Kind(LibraryKind),
    /// One library, even hidden.
    Library(Id),
}

impl Scope {
    /// SQL condition on a `library_id` column, with its bound values.
    pub fn condition(self, column: &str) -> Option<(String, Vec<rusqlite::types::Value>)> {
        match self {
            Scope::All => None,
            Scope::Shown => Some((
                format!("{column} IN (SELECT id FROM libraries WHERE NOT hidden)"),
                Vec::new(),
            )),
            Scope::Library(id) => Some((format!("{column} = ?"), vec![id.into()])),
            Scope::Kind(k) => Some((
                format!("{column} IN (SELECT id FROM libraries WHERE kind = ? AND NOT hidden)"),
                vec![k.as_str().to_owned().into()],
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Epub,
    Cbz,
    Cbr,
    Pdf,
}
str_enum!(Format { Epub => "epub", Cbz => "cbz", Cbr => "cbr", Pdf => "pdf" });

impl Format {
    /// Edits are written back into the file itself (not only the database).
    pub fn writes_metadata(self) -> bool {
        matches!(self, Format::Epub | Format::Cbz | Format::Pdf)
    }

    pub fn label(self) -> &'static str {
        match self {
            Format::Epub => "EPUB",
            Format::Cbz => "CBZ",
            Format::Cbr => "CBR",
            Format::Pdf => "PDF",
        }
    }
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "epub" => Some(Format::Epub),
            "cbz" | "zip" => Some(Format::Cbz),
            "cbr" | "rar" => Some(Format::Cbr),
            "pdf" => Some(Format::Pdf),
            _ => None,
        }
    }
}

/// Ordered by progress: unread < reading < read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum ReadStatus {
    #[default]
    Unread,
    Reading,
    Read,
}
str_enum!(ReadStatus { Unread => "unread", Reading => "reading", Read => "read" });

impl ReadStatus {
    pub fn label(self) -> &'static str {
        match self {
            ReadStatus::Unread => "Unread",
            ReadStatus::Reading => "Reading",
            ReadStatus::Read => "Read",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Library {
    pub id: Id,
    pub name: String,
    pub root_path: PathBuf,
    pub kind: LibraryKind,
    pub last_scan_at: Option<i64>,
    /// Path template used to organize files, e.g. `{series}/{authors} - {title}`.
    pub organize_format: Option<String>,
    /// Left out of the combined views (home, types, search) until shown again.
    /// Still scanned, and still synced with devices.
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub id: Id,
    pub library_id: Id,
    pub name: String,
    pub description: Option<String>,
    pub cover_path: Option<PathBuf>,
    pub book_count: i64,
    pub read_count: i64,
    /// Books that are EPUB 2 (or older) and could be upgraded.
    pub upgradable_count: i64,
    /// Books that are CBR and could be converted to CBZ.
    pub convertible_count: i64,
    pub locked: bool,
    /// Authors of its books, the most frequent first.
    pub authors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Book {
    pub id: Id,
    pub library_id: Id,
    pub series_id: Option<Id>,
    pub series_name: Option<String>,
    pub path: PathBuf,
    pub format: Format,
    pub size: i64,
    pub mtime: i64,
    pub title: String,
    pub authors: Vec<String>,
    pub series_index: Option<f32>,
    pub volume: Option<f32>,
    pub chapter: Option<f32>,
    pub description: Option<String>,
    pub language: Option<String>,
    pub publisher: Option<String>,
    pub published_at: Option<String>,
    pub page_count: Option<i64>,
    pub cover_path: Option<PathBuf>,
    pub read_status: ReadStatus,
    pub added_at: i64,
    pub meta_locked: bool,
    /// EPUB package version ("2.0", "3.0"…); unknown for other formats.
    pub epub_version: Option<String>,
    /// Share read (0..1), where the built-in reader or an e-reader left the book.
    pub progress: Option<f64>,
}

impl Book {
    /// An EPUB known to be older than EPUB 3.
    pub fn epub_upgradable(&self) -> bool {
        self.format == Format::Epub
            && self
                .epub_version
                .as_deref()
                .is_some_and(|v| !v.starts_with('3'))
    }

    /// Short label like "Vol. 3" or "Ch. 12" for cover badges.
    pub fn number_label(&self) -> Option<String> {
        let fmt = |n: f32| {
            if n.fract() == 0.0 {
                format!("{}", n as i64)
            } else {
                format!("{n}")
            }
        };
        // `series_index` is what the `#` column and the metadata editor show
        // (and what the user edits), so it wins over the parsed numbering.
        if let Some(i) = self.series_index {
            return Some(if self.volume == Some(i) && self.chapter.is_none() {
                format!("Vol. {}", fmt(i))
            } else {
                format!("#{}", fmt(i))
            });
        }
        match (self.volume, self.chapter) {
            (Some(v), _) => Some(format!("Vol. {}", fmt(v))),
            (None, Some(c)) => Some(format!("#{}", fmt(c))),
            _ => None,
        }
    }
}

/// Metadata extracted from a file (all optional: extractors are best effort).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BookMeta {
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub series: Option<String>,
    pub series_index: Option<f32>,
    pub volume: Option<f32>,
    pub chapter: Option<f32>,
    pub description: Option<String>,
    pub language: Option<String>,
    pub publisher: Option<String>,
    pub published_at: Option<String>,
    pub page_count: Option<i64>,
    /// EPUB package version.
    pub epub_version: Option<String>,
}

/// Fields the user may edit manually. Saving locks the book metadata.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BookEdit {
    pub title: String,
    pub authors: Vec<String>,
    pub series: Option<String>,
    pub series_index: Option<f32>,
    pub description: Option<String>,
    pub language: Option<String>,
    pub publisher: Option<String>,
    pub published_at: Option<String>,
}

impl From<&Book> for BookEdit {
    /// The metadata the library holds for a book.
    fn from(b: &Book) -> Self {
        BookEdit {
            title: b.title.clone(),
            authors: b.authors.clone(),
            series: b.series_name.clone(),
            series_index: b.series_index.or(b.volume).or(b.chapter),
            description: b.description.clone(),
            language: b.language.clone(),
            publisher: b.publisher.clone(),
            published_at: b.published_at.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortBy {
    #[default]
    Title,
    RecentlyAdded,
    Author,
}

impl SortBy {
    pub const ALL: &'static [SortBy] = &[SortBy::Title, SortBy::RecentlyAdded, SortBy::Author];
}

impl fmt::Display for SortBy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SortBy::Title => "Title",
            SortBy::RecentlyAdded => "Recently added",
            SortBy::Author => "Author",
        })
    }
}

/// Pages of a book shown behind its detail page and behind the hovered card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageBackground {
    /// The pages slowly scroll.
    #[default]
    Scrolling,
    /// The pages stay still.
    Still,
    Off,
}

impl PageBackground {
    pub const ALL: &'static [PageBackground] = &[
        PageBackground::Scrolling,
        PageBackground::Still,
        PageBackground::Off,
    ];
}

impl fmt::Display for PageBackground {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PageBackground::Scrolling => "Scrolling pages",
            PageBackground::Still => "Still pages",
            PageBackground::Off => "Off",
        })
    }
}

/// Where books of a format open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReaderKind {
    /// Inside calibrs: foliate-js in the system webview for EPUB, a page viewer for
    /// comics and PDFs.
    #[default]
    Builtin,
    /// The configured command, or the system default application.
    External,
}

impl ReaderKind {
    pub const ALL: &'static [ReaderKind] = &[ReaderKind::Builtin, ReaderKind::External];
}

impl fmt::Display for ReaderKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ReaderKind::Builtin => "Built-in",
            ReaderKind::External => "External",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_from_extension() {
        assert_eq!(Format::from_path(Path::new("/a/B.CBZ")), Some(Format::Cbz));
        assert_eq!(Format::from_path(Path::new("x.epub")), Some(Format::Epub));
        assert_eq!(Format::from_path(Path::new("x.txt")), None);
    }

    #[test]
    fn enums_roundtrip() {
        for k in LibraryKind::ALL {
            assert_eq!(LibraryKind::parse(k.as_str()), Some(*k));
        }
        for f in Format::ALL {
            assert_eq!(Format::parse(f.as_str()), Some(*f));
        }
        for r in ReadStatus::ALL {
            assert_eq!(ReadStatus::parse(r.as_str()), Some(*r));
        }
    }
}
