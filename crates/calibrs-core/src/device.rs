//! Detection of e-readers connected over USB mass storage.
//!
//! A connected Kobo is mounted as a regular volume containing a `.kobo`
//! directory. Detection only looks at mounted volumes, so it needs no USB access.

use crate::error::{Error, Result};
use crate::metadata;
use crate::model::{Book, BookEdit, Format};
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

/// Name of the folder on the device that receives the books sent by calibrs.
const SEND_DIR: &str = "calibrs";

/// Send an EPUB to a device, converting it to KEPUB on the fly. The library
/// file is left untouched. Returns the path written on the device.
pub fn send_epub(book: &Path, device: &Device) -> Result<PathBuf> {
    if Format::from_path(book) != Some(Format::Epub) {
        return Err(Error::Unsupported(book.to_owned()));
    }
    let epub = std::fs::read(book)?;
    write_kepub(book, &epub, device)
}

/// Send a CBZ (or CBR) comic to a device. The pages are resized for the
/// e-reader (with `comically`), packaged as a fixed-layout EPUB that carries the
/// library's metadata (so the book is recognised on the device), then converted
/// to KEPUB. The library file is left untouched. `right_to_left` is for manga.
/// Returns the path written on the device.
pub fn send_comic(entry: &Book, device: &Device, right_to_left: bool) -> Result<PathBuf> {
    let book = entry.path.as_path();
    if !matches!(Format::from_path(book), Some(Format::Cbz | Format::Cbr)) {
        return Err(Error::Unsupported(book.to_owned()));
    }
    let invalid = |reason: String| Error::Invalid {
        path: book.to_owned(),
        reason,
    };
    let work = tempfile::tempdir()?;
    let config = comically_core::ComicConfig {
        device: comically_core::DevicePreset {
            name: "Kobo Libra 2".into(),
            dimensions: (1264, 1680),
        },
        right_to_left,
        output_format: comically_core::OutputFormat::Epub,
        ..Default::default()
    };
    let outcome = std::sync::Mutex::new(None);
    comically_core::process_file(0, book.to_owned(), &config, work.path(), |event| {
        if let comically_core::ProgressEvent::Finished { result, .. } = event {
            *outcome.lock().unwrap() = Some(result.map(|_| ()));
        }
    });
    match outcome.into_inner().unwrap() {
        Some(Ok(())) => {}
        Some(Err(e)) => return Err(invalid(e.to_string())),
        None => return Err(invalid("conversion did not finish".into())),
    }
    let stem = book.file_stem().unwrap_or_default();
    let epub = std::fs::read(work.path().join(stem).with_extension("epub")).or_else(|_| {
        // `with_extension` would eat dots in the name; comically appends instead.
        let mut name = stem.to_owned();
        name.push(".epub");
        std::fs::read(work.path().join(name))
    })?;
    let mut edit = BookEdit::from(entry);
    edit.language.get_or_insert_with(|| "en-US".to_owned());
    let epub = metadata::epub_write::patch_epub_bytes(&epub, &edit)?;
    write_kepub(book, &epub, device)
}

/// Convert an EPUB to KEPUB and write it atomically into the device's
/// `calibrs` folder, named after `book`.
fn write_kepub(book: &Path, epub: &[u8], device: &Device) -> Result<PathBuf> {
    let invalid = |reason: String| Error::Invalid {
        path: book.to_owned(),
        reason,
    };
    let converted = kepubverto::convert(epub).map_err(|e| invalid(e.to_string()))?;

    let stem = book
        .file_stem()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    let stem: String = stem
        .chars()
        .map(|c| {
            if c.is_control() || "/\\:*?\"<>|".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let stem = stem.trim().trim_end_matches(".kepub");
    let dir = device.mount.join(SEND_DIR);
    std::fs::create_dir_all(&dir)?;
    let target = dir.join(format!("{stem}.kepub.epub"));
    let tmp = dir.join(format!(".{stem}.calibrs-tmp"));

    let write = || -> Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        std::io::Write::write_all(&mut file, &converted.epub)?;
        file.sync_all()?;
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&tmp)?)?;
        if zip.by_name("mimetype").is_err() {
            return Err(invalid("converted book has no mimetype entry".into()));
        }
        std::fs::rename(&tmp, &target)?;
        Ok(())
    };
    write().inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_kobo(root: &Path) -> Device {
        let mount = root.join("KOBOeReader");
        std::fs::create_dir_all(mount.join(".kobo")).unwrap();
        std::fs::write(mount.join(".kobo/version"), "N1,3.0,4.0").unwrap();
        Device {
            kind: DeviceKind::Kobo,
            mount,
            book_count: None,
        }
    }

    fn sample_epub(path: &Path) {
        let container = r#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;
        let opf = r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">x</dc:identifier><dc:title>T</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c" href="c.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c"/></spine></package>"#;
        let page = r#"<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>T</title></head><body><p>Hello world.</p></body></html>"#;
        metadata::testutil::write_zip(
            path,
            &[
                ("mimetype", b"application/epub+zip"),
                ("META-INF/container.xml", container.as_bytes()),
                ("content.opf", opf.as_bytes()),
                ("c.xhtml", page.as_bytes()),
            ],
        );
    }

    #[test]
    fn send_epub_writes_a_kepub_and_keeps_the_original() {
        let dir = tempfile::tempdir().unwrap();
        let device = fake_kobo(dir.path());
        let book = dir.path().join("My: Book.epub");
        sample_epub(&book);
        let before = std::fs::read(&book).unwrap();

        let sent = send_epub(&book, &device).unwrap();
        assert_eq!(sent, device.mount.join("calibrs/My_ Book.kepub.epub"));
        let out = std::fs::read(&sent).unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(out)).unwrap();
        let mut page = String::new();
        std::io::Read::read_to_string(&mut zip.by_name("c.xhtml").unwrap(), &mut page).unwrap();
        assert!(page.contains("koboSpan"));
        assert_eq!(std::fs::read(&book).unwrap(), before);
        let leftovers: Vec<_> = std::fs::read_dir(device.mount.join("calibrs"))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(leftovers.len(), 1);
    }

    fn device_match(m: &crate::model::BookMeta) -> String {
        match_key(m.title.as_deref().unwrap_or_default(), &m.authors)
    }

    #[test]
    fn send_comic_writes_a_kepub_and_keeps_the_original() {
        let dir = tempfile::tempdir().unwrap();
        let device = fake_kobo(dir.path());
        let book = dir.path().join("My Comic. Vol 1.cbz");
        let (p0, p1) = (
            metadata::testutil::png([200, 10, 10]),
            metadata::testutil::png([10, 10, 200]),
        );
        metadata::testutil::write_zip(&book, &[("001.png", &p0), ("002.png", &p1)]);
        let before = std::fs::read(&book).unwrap();
        let entry = Book {
            path: book.clone(),
            format: Format::Cbz,
            title: "Le Titre".into(),
            authors: vec!["Jane Doe".into()],
            series_name: Some("Ma Série".into()),
            series_index: Some(2.0),
            id: 1,
            library_id: 1,
            series_id: None,
            size: 0,
            mtime: 0,
            volume: None,
            chapter: None,
            description: None,
            language: None,
            publisher: None,
            published_at: None,
            page_count: None,
            cover_path: None,
            read_status: crate::model::ReadStatus::Unread,
            added_at: 0,
            meta_locked: false,
            epub_version: None,
        };

        let sent = send_comic(&entry, &device, true).unwrap();
        assert_eq!(
            sent,
            device.mount.join("calibrs/My Comic. Vol 1.kepub.epub")
        );
        let zip = zip::ZipArchive::new(std::fs::File::open(&sent).unwrap()).unwrap();
        assert!(zip.file_names().flatten().any(|n| n.ends_with(".jpg")));
        let extracted = metadata::extract(&sent).unwrap().meta;
        assert_eq!(extracted.title.as_deref(), Some("Le Titre"));
        assert_eq!(extracted.authors, vec!["Jane Doe".to_owned()]);
        assert_eq!(extracted.series.as_deref(), Some("Ma Série"));
        assert_eq!(
            device_match(&extracted),
            match_key("Le Titre", &["Jane Doe".to_owned()])
        );
        assert_eq!(std::fs::read(&book).unwrap(), before);
        assert_eq!(
            std::fs::read_dir(device.mount.join("calibrs"))
                .unwrap()
                .count(),
            1
        );
        assert!(matches!(
            send_comic(
                &Book {
                    path: sent.clone(),
                    format: Format::Epub,
                    ..entry.clone()
                },
                &device,
                false
            ),
            Err(Error::Unsupported(_))
        ));
    }

    #[test]
    fn send_epub_refuses_other_formats_and_invalid_files() {
        let dir = tempfile::tempdir().unwrap();
        let device = fake_kobo(dir.path());
        let cbz = dir.path().join("a.cbz");
        std::fs::write(&cbz, b"x").unwrap();
        assert!(matches!(
            send_epub(&cbz, &device),
            Err(Error::Unsupported(_))
        ));

        let bad = dir.path().join("bad.epub");
        std::fs::write(&bad, b"not a zip").unwrap();
        assert!(send_epub(&bad, &device).is_err());
        assert!(
            !device.mount.join("calibrs").exists()
                || std::fs::read_dir(device.mount.join("calibrs"))
                    .unwrap()
                    .next()
                    .is_none()
        );
    }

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
