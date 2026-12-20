//! Metadata and cover extraction from book files. Extractors are best effort:
//! missing information is simply left empty.

pub mod comic;
pub mod comic_convert;
pub mod comic_write;
pub mod epub;
pub mod epub_cover;
pub mod epub_upgrade;
pub mod epub_write;
pub mod filename;
pub mod pdf;
pub mod pdf_write;

use crate::model::{BookMeta, Format};
use crate::{Error, Result};
use std::path::Path;

/// What an extractor found in a file.
#[derive(Debug, Default)]
pub struct Extracted {
    pub meta: BookMeta,
    /// Raw bytes of the cover image (any format supported by `image`).
    pub cover: Option<Vec<u8>>,
}

pub fn extract(path: &Path) -> Result<Extracted> {
    match Format::from_path(path) {
        Some(Format::Epub) => epub::extract(path),
        Some(Format::Cbz) => comic::extract_cbz(path),
        Some(Format::Cbr) => comic::extract_cbr(path),
        Some(Format::Pdf) => pdf::extract(path),
        None => Err(Error::Unsupported(path.to_owned())),
    }
}

/// A ZIP archive read through a large buffer. Network mounts (SMB over GVFS)
/// pay a round trip per read call, so small unbuffered reads crawl there.
pub(crate) type Zip = zip::ZipArchive<std::io::BufReader<std::fs::File>>;

/// Buffer size for archive I/O on possibly remote files.
pub(crate) const IO_BUFFER: usize = 1 << 20;

pub(crate) fn open_zip(path: &Path) -> Result<Zip> {
    let file = std::fs::File::open(path)?;
    Ok(zip::ZipArchive::new(std::io::BufReader::with_capacity(
        IO_BUFFER, file,
    ))?)
}

pub(crate) fn is_image_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    !lower.contains("__macosx/")
        && [".jpg", ".jpeg", ".png", ".webp", ".gif", ".bmp"]
            .iter()
            .any(|e| lower.ends_with(e))
}

/// Remove HTML tags and collapse whitespace (descriptions are often HTML).
pub(crate) fn strip_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Trimmed, non-empty string.
pub(crate) fn non_empty(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

#[cfg(test)]
pub(crate) mod testutil {
    use std::io::Write;
    use std::path::Path;
    use zip::write::SimpleFileOptions;

    /// Write a zip file with the given (name, content) entries.
    pub fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for (name, data) in entries {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }

    /// A tiny valid PNG of the given color.
    pub fn png(rgb: [u8; 3]) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(4, 6, image::Rgb(rgb));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_html_tags() {
        assert_eq!(
            strip_html("<p>Hello <b>world</b> &amp; co</p>\n"),
            "Hello world & co"
        );
    }

    #[test]
    fn image_names() {
        assert!(is_image_name("a/B.JPG"));
        assert!(!is_image_name("__MACOSX/a.jpg"));
        assert!(!is_image_name("ComicInfo.xml"));
    }
}
