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
    /// Serial number, read from `.kobo/version`.
    pub serial: Option<String>,
    /// Model, recognised from the ID in `.kobo/version`.
    pub model: Option<&'static KoboModel>,
}

/// A Kobo model and its screen, used to size the comic pages sent to it.
#[derive(Debug, PartialEq, Eq)]
pub struct KoboModel {
    pub name: &'static str,
    /// Screen size in portrait, in pixels.
    pub width: u32,
    pub height: u32,
    /// Colour (Kaleido) screen.
    pub color: bool,
    /// Last digits of the model ID ending `.kobo/version`.
    ids: &'static [u16],
}

impl std::fmt::Display for KoboModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name)
    }
}

const fn model(
    name: &'static str,
    (width, height): (u32, u32),
    color: bool,
    ids: &'static [u16],
) -> KoboModel {
    KoboModel {
        name,
        width,
        height,
        color,
        ids,
    }
}

/// Known Kobo models, most recent first.
pub static KOBO_MODELS: &[KoboModel] = &[
    model("Kobo Libra Colour", (1264, 1680), true, &[390]),
    model("Kobo Clara Colour", (1072, 1448), true, &[393]),
    model("Kobo Clara BW", (1072, 1448), false, &[391]),
    model("Kobo Elipsa 2E", (1404, 1872), false, &[389]),
    model("Kobo Libra 2", (1264, 1680), false, &[388]),
    model("Kobo Clara 2E", (1072, 1448), false, &[386]),
    model("Kobo Elipsa", (1404, 1872), false, &[387]),
    model("Kobo Sage", (1440, 1920), false, &[383]),
    model("Kobo Nia", (758, 1024), false, &[382]),
    model("Kobo Libra H2O", (1264, 1680), false, &[384]),
    model("Kobo Forma", (1440, 1920), false, &[377, 380]),
    model("Kobo Clara HD", (1072, 1448), false, &[376]),
    model("Kobo Aura ONE", (1404, 1872), false, &[373, 381]),
    model("Kobo Aura H2O Edition 2", (1080, 1440), false, &[374, 378]),
    model("Kobo Aura Edition 2", (758, 1024), false, &[375, 379]),
    model("Kobo Glo HD", (1072, 1448), false, &[371]),
    model("Kobo Aura H2O", (1080, 1430), false, &[370]),
    model("Kobo Aura", (758, 1024), false, &[360]),
    model("Kobo Aura HD", (1080, 1440), false, &[350]),
    model("Kobo Glo", (758, 1024), false, &[330]),
    model("Kobo Mini", (600, 800), false, &[340]),
    model("Kobo Touch", (600, 800), false, &[310, 320, 372]),
];

/// The model used when the device is not recognised.
pub fn default_model() -> &'static KoboModel {
    KOBO_MODELS
        .iter()
        .find(|m| m.name == "Kobo Libra 2")
        .expect("Libra 2 is listed")
}

impl KoboModel {
    pub fn by_name(name: &str) -> Option<&'static KoboModel> {
        KOBO_MODELS.iter().find(|m| m.name == name)
    }

    pub fn profile(&self) -> ComicProfile {
        ComicProfile {
            model: Some(self.name.to_owned()),
            width: self.width,
            height: self.height,
            color: self.color,
        }
    }
}

/// How the pages of a comic are prepared for a device.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ComicProfile {
    /// Name of the [`KoboModel`] the size comes from; `None` for a custom size.
    pub model: Option<String>,
    /// Screen size in portrait, in pixels: pages are fitted into it.
    pub width: u32,
    pub height: u32,
    /// Keep the colours instead of converting the pages to grayscale.
    pub color: bool,
}

/// Serial number and model read from the content of `.kobo/version`
/// (`serial,kernel,firmware,…,00000000-0000-0000-0000-000000000390`).
fn parse_version(version: &str) -> (Option<String>, Option<&'static KoboModel>) {
    let fields: Vec<&str> = version.trim().split(',').map(str::trim).collect();
    let serial = fields
        .first()
        .filter(|s| !s.is_empty())
        .map(|s| (*s).to_owned());
    let model = fields
        .last()
        .and_then(|id| id.rsplit('-').next())
        .and_then(|id| id.parse::<u16>().ok())
        .and_then(|id| KOBO_MODELS.iter().find(|m| m.ids.contains(&id)));
    (serial, model)
}

/// A book file found on a device.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceBook {
    pub path: PathBuf,
    pub title: String,
    pub authors: Vec<String>,
    /// Series read from the file, with the position in it.
    pub series: Option<String>,
    pub series_index: Option<f32>,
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
                series: meta.series,
                series_index: meta.series_index,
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
    let version = std::fs::read_to_string(kobo.join("version")).ok();
    if version.is_none() && !kobo.join("KoboReader.sqlite").is_file() {
        return None;
    }
    let (serial, model) = version.as_deref().map(parse_version).unwrap_or_default();
    Some(Device {
        kind: DeviceKind::Kobo,
        mount: mount.to_owned(),
        book_count: None,
        serial,
        model,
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

/// The KEPUB already on a device for the book `title` by `authors`, among the
/// books listed on it: a resend overwrites it in place, so the Kobo keeps the
/// same entry and the reading progress made on it.
pub fn existing_kepub<'a>(
    on_device: &'a [DeviceBook],
    title: &str,
    authors: &[String],
) -> Option<&'a Path> {
    let key = match_key(title, authors);
    on_device
        .iter()
        .filter(|b| match_key(&b.title, &b.authors) == key)
        .map(|b| b.path.as_path())
        .find(|p| is_kepub(p))
}

fn is_kepub(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.to_lowercase().ends_with(".kepub.epub"))
}

/// Send an EPUB to a device, converting it to KEPUB on the fly. The library
/// file is left untouched. `replace` is a KEPUB already on the device to
/// overwrite (see [`existing_kepub`]); otherwise the book goes to the `calibrs`
/// folder. Returns the path written on the device.
pub fn send_epub(book: &Path, device: &Device, replace: Option<&Path>) -> Result<PathBuf> {
    if Format::from_path(book) != Some(Format::Epub) {
        return Err(Error::Unsupported(book.to_owned()));
    }
    let epub = std::fs::read(book)?;
    write_kepub(book, &epub, device, replace)
}

/// Send a CBZ (or CBR) comic to a device. The pages are fitted into the
/// screen size of `profile`, packaged as a fixed-layout EPUB that carries the
/// library's metadata (so the book is recognised on the device), then converted
/// to KEPUB. Grayscale pages are tuned for e-ink by `comically`; colour pages
/// keep their colours. The library file is left untouched. `right_to_left` is
/// for manga. `replace` is as for [`send_epub`]. Returns the path written on the
/// device.
pub fn send_comic(
    entry: &Book,
    device: &Device,
    profile: &ComicProfile,
    right_to_left: bool,
    replace: Option<&Path>,
) -> Result<PathBuf> {
    let book = entry.path.as_path();
    if !matches!(Format::from_path(book), Some(Format::Cbz | Format::Cbr)) {
        return Err(Error::Unsupported(book.to_owned()));
    }
    if !(MIN_SIDE..=MAX_SIDE).contains(&profile.width)
        || !(MIN_SIDE..=MAX_SIDE).contains(&profile.height)
    {
        return Err(Error::Invalid {
            path: book.to_owned(),
            reason: format!(
                "screen size {}×{} is out of range",
                profile.width, profile.height
            ),
        });
    }
    let size = (profile.width, profile.height);
    let epub = if profile.color {
        crate::comic_epub::color_epub(book, size, right_to_left)?
    } else {
        grayscale_epub(book, profile, right_to_left)?
    };
    let mut edit = BookEdit::from(entry);
    edit.language.get_or_insert_with(|| "en-US".to_owned());
    let epub = metadata::epub_write::patch_epub_bytes(&epub, &edit)?;
    write_kepub(book, &epub, device, replace)
}

/// Smallest and largest screen side accepted, in pixels.
pub const MIN_SIDE: u32 = 200;
pub const MAX_SIDE: u32 = 4000;

/// Fixed-layout EPUB of grayscale pages tuned for e-ink, made by `comically`.
fn grayscale_epub(book: &Path, profile: &ComicProfile, right_to_left: bool) -> Result<Vec<u8>> {
    let invalid = |reason: String| Error::Invalid {
        path: book.to_owned(),
        reason,
    };
    let work = tempfile::tempdir()?;
    let config = comically_core::ComicConfig {
        device: comically_core::DevicePreset {
            name: profile
                .model
                .clone()
                .unwrap_or_else(|| "Custom".to_owned())
                .into(),
            dimensions: (profile.width, profile.height),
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
    Ok(epub)
}

/// CSS added to a fixed-layout book's KEPUB. The conversion wraps each page's
/// content in `div#book-columns > div#book-inner`, which have no height: a
/// page drawn as the CSS background of an empty `height: 100%` div (as
/// InDesign exports do) then collapses to nothing and its picture disappears.
/// The page's own size is set on `body`, so the divs can fill it.
const FIXED_LAYOUT_CSS: &str = "div#book-columns, div#book-inner { height: 100%; }";

/// The EPUB's package says its pages are pre-paginated (fixed layout).
fn is_fixed_layout(epub: &[u8]) -> bool {
    let fixed = || -> Option<bool> {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(epub)).ok()?;
        let container = metadata::epub::read_entry(&mut zip, "META-INF/container.xml").ok()?;
        let opf_path = metadata::epub::rootfile(&String::from_utf8_lossy(&container)).ok()?;
        let opf = metadata::epub::read_entry(&mut zip, &opf_path).ok()?;
        let opf = String::from_utf8_lossy(&opf);
        let doc = roxmltree::Document::parse(&opf).ok()?;
        Some(doc.descendants().any(|n| {
            n.has_tag_name("meta")
                && n.attribute("property") == Some("rendition:layout")
                && n.text().map(str::trim) == Some("pre-paginated")
        }))
    };
    fixed().unwrap_or(false)
}

/// Convert an EPUB to KEPUB and write it atomically over `replace`, or else
/// into the device's `calibrs` folder, named after `book`.
fn write_kepub(
    book: &Path,
    epub: &[u8],
    device: &Device,
    replace: Option<&Path>,
) -> Result<PathBuf> {
    let invalid = |reason: String| Error::Invalid {
        path: book.to_owned(),
        reason,
    };
    if let Some(r) = replace
        && (!r.starts_with(&device.mount) || !is_kepub(r))
    {
        return Err(invalid(format!(
            "{} is not a KEPUB on the device",
            r.display()
        )));
    }
    let mut options = kepubverto::Options::default();
    if is_fixed_layout(epub) {
        options.css.push(FIXED_LAYOUT_CSS.to_owned());
    }
    let converted = kepubverto::convert_with(epub, &options).map_err(|e| invalid(e.to_string()))?;
    let (dir, target) = match replace {
        Some(r) => (r.parent().unwrap_or(&device.mount).to_owned(), r.to_owned()),
        None => {
            let dir = device.mount.join(SEND_DIR);
            let target = dir.join(format!("{}.kepub.epub", kepub_stem(book)));
            (dir, target)
        }
    };
    std::fs::create_dir_all(&dir)?;
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let tmp = dir.join(format!(".{name}.calibrs-tmp"));

    let write = || -> Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        std::io::Write::write_all(&mut file, &converted.epub)?;
        crate::sync::sync_file(&file)?;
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

/// File name of the KEPUB sent for `book`, without the extension.
fn kepub_stem(book: &Path) -> String {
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
    stem.trim().trim_end_matches(".kepub").to_owned()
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
            serial: Some("N1".into()),
            model: None,
        }
    }

    fn sample_epub(path: &Path) {
        sample_epub_with(path, "");
    }

    /// A one-page EPUB 3 whose package metadata ends with `extra_meta`.
    fn sample_epub_with(path: &Path, extra_meta: &str) {
        let container = r#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;
        let opf = r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">x</dc:identifier><dc:title>T</dc:title><dc:language>en</dc:language>{extra_meta}</metadata><manifest><item id="c" href="c.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c"/></spine></package>"#;
        let opf = opf.replace("{extra_meta}", extra_meta);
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

    fn sent_page(sent: &Path) -> String {
        let out = std::fs::read(sent).unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(out)).unwrap();
        let mut page = String::new();
        std::io::Read::read_to_string(&mut zip.by_name("c.xhtml").unwrap(), &mut page).unwrap();
        page
    }

    #[test]
    fn fixed_layout_pages_fill_the_kobo_wrapper() {
        let dir = tempfile::tempdir().unwrap();
        let device = fake_kobo(dir.path());
        let fixed = dir.path().join("fixed.epub");
        sample_epub_with(
            &fixed,
            r#"<meta property="rendition:layout"> pre-paginated </meta>"#,
        );
        let page = sent_page(&send_epub(&fixed, &device, None).unwrap());
        assert!(page.contains("book-inner"), "converted: {page}");
        // kepubverto writes the rule compacted: `{height:100%;}`.
        assert!(page.contains("height:100%"), "converted: {page}");

        let flowing = dir.path().join("flowing.epub");
        sample_epub(&flowing);
        let page = sent_page(&send_epub(&flowing, &device, None).unwrap());
        assert!(page.contains("book-inner"));
        assert!(!page.contains("height:100%"));
    }

    #[test]
    fn send_epub_writes_a_kepub_and_keeps_the_original() {
        let dir = tempfile::tempdir().unwrap();
        let device = fake_kobo(dir.path());
        let book = dir.path().join("My: Book.epub");
        sample_epub(&book);
        let before = std::fs::read(&book).unwrap();

        let sent = send_epub(&book, &device, None).unwrap();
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

    #[test]
    fn resend_overwrites_the_kepub_already_on_the_device() {
        let dir = tempfile::tempdir().unwrap();
        let device = fake_kobo(dir.path());
        let book = dir.path().join("Renamed.epub");
        sample_epub(&book);
        let old = device.mount.join("Herbert, Frank/Dune.kepub.epub");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, b"old").unwrap();

        let sent = send_epub(&book, &device, Some(&old)).unwrap();
        assert_eq!(sent, old);
        assert!(zip::ZipArchive::new(std::fs::File::open(&old).unwrap()).is_ok());
        assert!(!device.mount.join("calibrs").exists());
        let files: Vec<_> = std::fs::read_dir(old.parent().unwrap())
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(files.len(), 1, "no temporary file left");

        // Only a KEPUB on the device itself is overwritten.
        let outside = dir.path().join("x.kepub.epub");
        assert!(send_epub(&book, &device, Some(&outside)).is_err());
        let plain = device.mount.join("Dune.epub");
        assert!(send_epub(&book, &device, Some(&plain)).is_err());
    }

    #[test]
    fn finds_the_kepub_of_a_book_on_the_device() {
        let on_device = |path: &str| DeviceBook {
            path: PathBuf::from(path),
            title: "Dune".into(),
            authors: vec!["Frank Herbert".into()],
            series: None,
            series_index: None,
            format: Format::Epub,
            size: 0,
            mtime: 0,
            cover: None,
        };
        let books = [
            on_device("/k/Dune.epub"),
            on_device("/k/calibrs/Dune.KEPUB.epub"),
        ];
        let authors = vec!["frank herbert".to_owned()];
        assert_eq!(
            existing_kepub(&books, "DUNE", &authors),
            Some(Path::new("/k/calibrs/Dune.KEPUB.epub"))
        );
        assert_eq!(existing_kepub(&books[..1], "Dune", &authors), None);
        assert_eq!(existing_kepub(&books, "Other", &authors), None);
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
            progress: None,
        };

        let sent = send_comic(&entry, &device, &default_model().profile(), true, None).unwrap();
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
                &default_model().profile(),
                false,
                None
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
            send_epub(&cbz, &device, None),
            Err(Error::Unsupported(_))
        ));

        let bad = dir.path().join("bad.epub");
        std::fs::write(&bad, b"not a zip").unwrap();
        assert!(send_epub(&bad, &device, None).is_err());
        assert!(
            !device.mount.join("calibrs").exists()
                || std::fs::read_dir(device.mount.join("calibrs"))
                    .unwrap()
                    .next()
                    .is_none()
        );
    }

    fn comic_entry(path: &Path) -> Book {
        Book {
            path: path.to_owned(),
            format: Format::Cbz,
            title: "Couleurs".into(),
            authors: vec!["Jane Doe".into()],
            series_name: None,
            series_index: None,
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
            progress: None,
        }
    }

    /// Decoded images of a sent book, in reading order.
    fn sent_pages(path: &Path) -> Vec<image::DynamicImage> {
        let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let mut names: Vec<String> = zip
            .file_names()
            .flatten()
            .filter(|n| n.ends_with(".jpg"))
            .map(|n| n.into_owned())
            .collect();
        names.sort();
        names
            .iter()
            .map(|n| {
                let mut bytes = Vec::new();
                std::io::Read::read_to_end(&mut zip.by_name(n).unwrap(), &mut bytes).unwrap();
                image::load_from_memory(&bytes).unwrap()
            })
            .collect()
    }

    fn colour_comic(path: &Path) {
        let page = |rgb: [u8; 3]| {
            let img = image::RgbImage::from_pixel(600, 900, image::Rgb(rgb));
            let mut png = Vec::new();
            img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                .unwrap();
            png
        };
        let (red, blue) = (page([220, 20, 20]), page([20, 20, 220]));
        metadata::testutil::write_zip(path, &[("10.png", &blue), ("2.png", &red)]);
    }

    #[test]
    fn send_comic_in_colour_keeps_colours_and_fits_the_screen() {
        let dir = tempfile::tempdir().unwrap();
        let device = fake_kobo(dir.path());
        let book = dir.path().join("Couleurs.cbz");
        colour_comic(&book);
        let profile = KoboModel::by_name("Kobo Clara Colour").unwrap().profile();
        assert!(profile.color);

        let sent = send_comic(&comic_entry(&book), &device, &profile, false, None).unwrap();
        let pages = sent_pages(&sent);
        assert_eq!(pages.len(), 2);
        // Natural order: "2.png" before "10.png".
        let first = pages[0].to_rgb8();
        let p = first.get_pixel(10, 10);
        assert!(p[0] > 180 && p[2] < 80, "first page should be red: {p:?}");
        for page in &pages {
            assert_eq!(page.color(), image::ColorType::Rgb8);
            // 600×900 fitted into 1072×1448: limited by the height.
            assert_eq!((page.width(), page.height()), (965, 1448));
        }
        let meta = metadata::extract(&sent).unwrap().meta;
        assert_eq!(meta.title.as_deref(), Some("Couleurs"));
        assert_eq!(meta.authors, vec!["Jane Doe".to_owned()]);
    }

    #[test]
    fn send_comic_in_grayscale_uses_the_custom_size() {
        let dir = tempfile::tempdir().unwrap();
        let device = fake_kobo(dir.path());
        let book = dir.path().join("Gris.cbz");
        colour_comic(&book);
        let profile = ComicProfile {
            model: None,
            width: 400,
            height: 500,
            color: false,
        };
        let sent = send_comic(&comic_entry(&book), &device, &profile, false, None).unwrap();
        for page in sent_pages(&sent) {
            assert_eq!(page.color(), image::ColorType::L8);
            assert!(page.width() <= 400 && page.height() <= 500);
            assert!(page.width() == 400 || page.height() == 500);
        }

        let tiny = ComicProfile {
            width: 10,
            ..profile
        };
        assert!(matches!(
            send_comic(&comic_entry(&book), &device, &tiny, false, None),
            Err(Error::Invalid { .. })
        ));
    }

    #[test]
    fn reads_serial_and_model_from_version() {
        let (serial, model) = parse_version(
            "N4182312345678,4.1.15,4.38.21908,4.1.15,4.1.15,00000000-0000-0000-0000-000000000393",
        );
        assert_eq!(serial.as_deref(), Some("N4182312345678"));
        assert_eq!(model.map(|m| m.name), Some("Kobo Clara Colour"));
        assert_eq!(parse_version("N1,3.0,4.0"), (Some("N1".into()), None));
        assert_eq!(parse_version(""), (None, None));
        assert!(KOBO_MODELS.iter().all(|m| m.width < m.height));
    }

    #[test]
    fn detects_kobo_volume() {
        let dir = tempfile::tempdir().unwrap();
        let kobo = dir.path().join("KOBOeReader");
        std::fs::create_dir_all(kobo.join(".kobo")).unwrap();
        std::fs::write(
            kobo.join(".kobo/version"),
            "N4282412345678,4.1.15,4.42.23296,4.1.15,4.1.15,00000000-0000-0000-0000-000000000390\n",
        )
        .unwrap();
        std::fs::create_dir_all(dir.path().join("USB STICK")).unwrap();

        let devices = detect_in(&[dir.path().to_owned()]);
        assert_eq!(
            devices,
            vec![Device {
                kind: DeviceKind::Kobo,
                mount: kobo,
                book_count: None,
                serial: Some("N4282412345678".into()),
                model: KoboModel::by_name("Kobo Libra Colour"),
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
