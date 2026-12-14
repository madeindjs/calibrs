//! Decide the title, series and numbering of a scanned file by combining
//! embedded metadata, folder layout and file name heuristics.

use crate::metadata::filename::{self, ParsedName};
use crate::model::{BookMeta, LibraryKind};
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub title: String,
    pub series: Option<String>,
    pub meta: BookMeta,
}

/// Walk up from the file's folder to the library root and return the first
/// folder that looks like a series name. Folders that are only numbering
/// ("Volume 01", "Chapter 3") are skipped, their numbers are returned.
fn folder_series(root: &Path, path: &Path) -> (Option<String>, ParsedName) {
    let mut numbering = ParsedName::default();
    let mut dir = path.parent();
    while let Some(d) = dir {
        if d == root || !d.starts_with(root) {
            break;
        }
        let name = d
            .file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_default();
        let parsed = filename::parse(&name);
        if parsed.series.is_none() && (parsed.volume.is_some() || parsed.chapter.is_some()) {
            numbering.volume = numbering.volume.or(parsed.volume);
            numbering.chapter = numbering.chapter.or(parsed.chapter);
            dir = d.parent();
            continue;
        }
        return (Some(parsed.title).filter(|t| !t.is_empty()), numbering);
    }
    (None, numbering)
}

pub fn resolve(kind: LibraryKind, root: &Path, path: &Path, mut meta: BookMeta) -> Resolved {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    let parsed = filename::parse(&stem);

    // The file's own numbering is the source of truth for the series index:
    // ComicInfo `Number` (chapter) before `Volume`, ahead of anything guessed
    // from the file or folder names.
    if meta.series_index.is_none() {
        meta.series_index = meta.chapter.or(meta.volume);
    }

    let series = if kind.folder_is_series() {
        let (folder, numbering) = folder_series(root, path);
        meta.volume = meta.volume.or(parsed.volume).or(numbering.volume);
        meta.chapter = meta.chapter.or(parsed.chapter).or(numbering.chapter);
        meta.series.clone().or(folder).or(parsed.series.clone())
    } else {
        // Book folders are usually authors: only trust explicit markers.
        meta.volume = meta.volume.or(parsed.volume);
        meta.series
            .clone()
            .or(parsed.series.clone().filter(|_| parsed.volume.is_some()))
    };
    meta.series = series.clone();

    let title = meta
        .title
        .clone()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| {
            if parsed.title.is_empty() {
                stem.into_owned()
            } else {
                parsed.title
            }
        });

    Resolved {
        title,
        series,
        meta,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(kind: LibraryKind, rel: &str, meta: BookMeta) -> Resolved {
        resolve(kind, Path::new("/lib"), &Path::new("/lib").join(rel), meta)
    }

    #[test]
    fn manga_folder_is_series() {
        let res = r(
            LibraryKind::Manga,
            "One Piece/Vol. 03.cbz",
            BookMeta::default(),
        );
        assert_eq!(res.series.as_deref(), Some("One Piece"));
        assert_eq!(res.meta.volume, Some(3.0));
        assert_eq!(res.title, "Vol. 03");
    }

    #[test]
    fn numbering_folders_are_skipped() {
        let res = r(
            LibraryKind::Manga,
            "Berserk/Volume 02/c010.cbz",
            BookMeta::default(),
        );
        assert_eq!(res.series.as_deref(), Some("Berserk"));
        assert_eq!((res.meta.volume, res.meta.chapter), (Some(2.0), Some(10.0)));
    }

    #[test]
    fn loose_comic_uses_file_name() {
        let res = r(LibraryKind::Comics, "Saga #12.cbz", BookMeta::default());
        assert_eq!(res.series.as_deref(), Some("Saga"));
        assert_eq!(res.meta.chapter, Some(12.0));
    }

    #[test]
    fn metadata_wins() {
        let meta = BookMeta {
            title: Some("Romance Dawn".into()),
            series: Some("One Piece".into()),
            volume: Some(1.0),
            ..Default::default()
        };
        let res = r(LibraryKind::Manga, "Misc/whatever v9.cbz", meta);
        assert_eq!(res.series.as_deref(), Some("One Piece"));
        assert_eq!(res.meta.volume, Some(1.0));
        assert_eq!(res.title, "Romance Dawn");
    }

    #[test]
    fn books_ignore_author_folders_and_bare_numbers() {
        let res = r(
            LibraryKind::Books,
            "George Orwell/1984.epub",
            BookMeta::default(),
        );
        assert_eq!(res.series, None);
        assert_eq!(res.meta.chapter, None);
        assert_eq!(res.title, "1984");
    }

    #[test]
    fn books_accept_explicit_volume_markers() {
        let res = r(
            LibraryKind::Books,
            "Authors/Les Misérables Tome 2.epub",
            BookMeta::default(),
        );
        assert_eq!(res.series.as_deref(), Some("Les Misérables"));
        assert_eq!(res.meta.volume, Some(2.0));
    }
}
