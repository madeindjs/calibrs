//! Comic archives (CBZ / CBR) with optional ComicInfo.xml.

use super::{Extracted, is_image_name, non_empty, strip_html};
use crate::Result;
use crate::model::BookMeta;
use std::io::Read;
use std::path::Path;

/// Parse a ComicInfo.xml document (Anansi project schema).
/// Returns the metadata and the 0-based index of the front cover page, if specified.
pub(crate) fn parse_comic_info(xml: &str) -> Result<(BookMeta, Option<usize>)> {
    let doc = roxmltree::Document::parse(xml)?;
    let mut meta = BookMeta::default();
    let mut year = None;
    let mut month = None;
    let mut day = None;
    let mut cover_page = None;
    for node in doc.root_element().children().filter(|n| n.is_element()) {
        let text = node.text().and_then(non_empty);
        match node.tag_name().name() {
            "Title" => meta.title = text,
            "Series" => meta.series = text,
            "Number" => meta.chapter = text.and_then(|t| t.parse().ok()),
            "Volume" => meta.volume = text.and_then(|t| t.parse().ok()),
            "Summary" => meta.description = text.map(|t| strip_html(&t)),
            "Writer" => {
                meta.authors = text
                    .map(|t| t.split([',', ';']).filter_map(non_empty).collect())
                    .unwrap_or_default()
            }
            "Publisher" => meta.publisher = text,
            "LanguageISO" => meta.language = text,
            "PageCount" => meta.page_count = text.and_then(|t| t.parse().ok()),
            "Year" => year = text.and_then(|t| t.parse::<u32>().ok()),
            "Month" => month = text.and_then(|t| t.parse::<u32>().ok()),
            "Day" => day = text.and_then(|t| t.parse::<u32>().ok()),
            "Pages" => {
                cover_page = node
                    .children()
                    .find(|p| p.attribute("Type") == Some("FrontCover"))
                    .and_then(|p| p.attribute("Image"))
                    .and_then(|i| i.parse().ok());
            }
            _ => {}
        }
    }
    meta.published_at = match (year, month, day) {
        (Some(y), Some(m), Some(d)) => Some(format!("{y:04}-{m:02}-{d:02}")),
        (Some(y), Some(m), None) => Some(format!("{y:04}-{m:02}")),
        (Some(y), _, _) => Some(format!("{y:04}")),
        _ => None,
    };
    Ok((meta, cover_page))
}

fn is_comic_info(name: &str) -> bool {
    name.rsplit('/')
        .next()
        .is_some_and(|n| n.eq_ignore_ascii_case("ComicInfo.xml"))
}

/// Sort page names naturally and pick the cover name.
fn pick_cover(mut images: Vec<String>, cover_page: Option<usize>) -> (usize, Option<String>) {
    images.sort_by(|a, b| natord::compare_ignore_case(a, b));
    let count = images.len();
    let idx = cover_page.filter(|i| *i < count).unwrap_or(0);
    (count, images.into_iter().nth(idx))
}

fn finish(
    info: Option<String>,
    images: Vec<String>,
    read: impl FnOnce(&str) -> Option<Vec<u8>>,
) -> Extracted {
    let (mut meta, cover_page) = info
        .and_then(|xml| match parse_comic_info(&xml) {
            Ok(r) => Some(r),
            Err(e) => {
                tracing::warn!("invalid ComicInfo.xml: {e}");
                None
            }
        })
        .unwrap_or_default();
    let (count, cover_name) = pick_cover(images, cover_page);
    if meta.page_count.is_none() && count > 0 {
        meta.page_count = Some(count as i64);
    }
    let cover = cover_name.and_then(|n| read(&n));
    Extracted { meta, cover }
}

/// Name and text of the ComicInfo.xml entry of a CBZ, if it has one.
pub(crate) fn find_comic_info(
    zip: &mut zip::ZipArchive<std::fs::File>,
) -> Option<(String, String)> {
    let name = zip
        .file_names()
        .filter_map(|n| n.ok())
        .find(|n| is_comic_info(n))?
        .into_owned();
    let mut buf = Vec::new();
    zip.by_name(&name).ok()?.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf)
        .trim_start_matches('\u{feff}')
        .to_owned();
    Some((name, text))
}

pub fn extract_cbz(path: &Path) -> Result<Extracted> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path)?)?;
    let names: Vec<String> = zip
        .file_names()
        .filter_map(|n| n.ok())
        .map(|n| n.into_owned())
        .collect();
    let mut read = |name: &str| -> Option<Vec<u8>> {
        let mut f = zip.by_name(name).ok()?;
        let mut buf = Vec::new();
        f.read_to_end(&mut buf).ok()?;
        Some(buf)
    };
    let info = names
        .iter()
        .find(|n| is_comic_info(n))
        .and_then(|n| read(n))
        .map(|b| String::from_utf8_lossy(&b).into_owned());
    let images = names.into_iter().filter(|n| is_image_name(n)).collect();
    Ok(finish(info, images, read))
}

#[cfg(feature = "cbr")]
pub fn extract_cbr(path: &Path) -> Result<Extracted> {
    use crate::Error;
    use std::collections::HashMap;
    let invalid = |e: unrar::error::UnrarError| Error::Invalid {
        path: path.to_owned(),
        reason: e.to_string(),
    };

    let mut images = Vec::new();
    let mut info_name = None;
    for entry in unrar::Archive::new(path)
        .open_for_listing()
        .map_err(invalid)?
    {
        let entry = entry.map_err(invalid)?;
        if !entry.is_file() {
            continue;
        }
        let name = entry.filename.to_string_lossy().replace('\\', "/");
        if is_comic_info(&name) {
            info_name = Some(name);
        } else if is_image_name(&name) {
            images.push(name);
        }
    }

    // Read ComicInfo first (needed to pick the cover page), then the cover.
    let read_entries = |wanted: &[&str]| -> Result<HashMap<String, Vec<u8>>> {
        let mut found = HashMap::new();
        let mut archive = unrar::Archive::new(path)
            .open_for_processing()
            .map_err(invalid)?;
        while let Some(header) = archive.read_header().map_err(invalid)? {
            let name = header.entry().filename.to_string_lossy().replace('\\', "/");
            archive = if wanted.contains(&name.as_str()) {
                let (data, rest) = header.read().map_err(invalid)?;
                found.insert(name, data);
                if found.len() == wanted.len() {
                    break;
                }
                rest
            } else {
                header.skip().map_err(invalid)?
            };
        }
        Ok(found)
    };

    let info = match &info_name {
        Some(n) => read_entries(&[n])?
            .remove(n)
            .map(|b| String::from_utf8_lossy(&b).into_owned()),
        None => None,
    };
    Ok(finish(info, images, |name| {
        read_entries(&[name]).ok()?.remove(name)
    }))
}

#[cfg(not(feature = "cbr"))]
pub fn extract_cbr(path: &Path) -> Result<Extracted> {
    Err(crate::Error::Unsupported(path.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::testutil::{png, write_zip};

    const INFO: &str = r#"<?xml version="1.0"?>
<ComicInfo xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <Title>Romance Dawn</Title>
  <Series>One Piece</Series>
  <Number>1</Number>
  <Volume>1</Volume>
  <Summary>Luffy sets sail.</Summary>
  <Writer>Eiichiro Oda, Someone Else</Writer>
  <Year>1997</Year><Month>12</Month>
  <LanguageISO>ja</LanguageISO>
  <Manga>YesAndRightToLeft</Manga>
  <Pages><Page Image="0" Type="Story"/><Page Image="1" Type="FrontCover"/></Pages>
</ComicInfo>"#;

    #[test]
    fn comic_info_fields() {
        let (m, cover) = parse_comic_info(INFO).unwrap();
        assert_eq!(m.title.as_deref(), Some("Romance Dawn"));
        assert_eq!(m.series.as_deref(), Some("One Piece"));
        assert_eq!((m.volume, m.chapter), (Some(1.0), Some(1.0)));
        assert_eq!(m.authors, ["Eiichiro Oda", "Someone Else"]);
        assert_eq!(m.published_at.as_deref(), Some("1997-12"));
        assert_eq!(m.language.as_deref(), Some("ja"));
        assert_eq!(cover, Some(1));
    }

    #[test]
    fn cbz_first_page_in_natural_order_is_cover() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.cbz");
        let (p1, p2, p10) = (png([1, 1, 1]), png([2, 2, 2]), png([10, 10, 10]));
        write_zip(
            &path,
            &[
                ("page10.png", &p10),
                ("page2.png", &p2),
                ("page1.png", &p1),
                ("notes.txt", b"hi"),
            ],
        );
        let ex = extract_cbz(&path).unwrap();
        assert_eq!(ex.cover, Some(p1));
        assert_eq!(ex.meta.page_count, Some(3));
        assert_eq!(ex.meta.series, None);
    }

    #[test]
    fn cbz_with_comic_info_front_cover() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.cbz");
        let (p0, p1) = (png([0, 0, 0]), png([1, 1, 1]));
        write_zip(
            &path,
            &[
                ("sub/ComicInfo.xml", INFO.as_bytes()),
                ("sub/000.png", &p0),
                ("sub/001.png", &p1),
            ],
        );
        let ex = extract_cbz(&path).unwrap();
        assert_eq!(ex.meta.series.as_deref(), Some("One Piece"));
        assert_eq!(ex.cover, Some(p1));
    }
}
