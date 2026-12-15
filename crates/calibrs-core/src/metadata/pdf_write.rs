//! Write metadata into a PDF.
//!
//! Standard fields go to the Info dictionary (`Title`, `Author`, `Subject`,
//! `CreationDate` as the publication date) and the catalog (`Lang`).
//! `Publisher`, `Series` and `SeriesIndex` are custom Info keys: no PDF reader
//! shows them, but calibrs reads them back.

use super::pdf::decode_pdf_string;
use crate::model::BookEdit;
use crate::{Error, Result};
use lopdf::{Dictionary, Document, Object, StringFormat};
use std::path::Path;

/// What we store in (and read from) a PDF beyond what hayro exposes.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct PdfFields {
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub description: Option<String>,
    pub publisher: Option<String>,
    pub published_at: Option<String>,
    pub language: Option<String>,
    pub series: Option<String>,
    pub series_index: Option<f32>,
}

fn clean(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

fn number(n: f32) -> String {
    if n.fract() == 0.0 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// `1965-08-01` / `1965-08` / `1965` -> `D:19650801` (and so on).
fn date_to_pdf(s: &str) -> Option<String> {
    let mut parts = s.trim().get(..10.min(s.trim().len()))?.split('-');
    let y = parts.next()?;
    if y.len() != 4 || !y.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut out = format!("D:{y}");
    for part in parts.take(2) {
        if part.len() != 2 || !part.bytes().all(|b| b.is_ascii_digit()) {
            break;
        }
        out.push_str(part);
    }
    Some(out)
}

/// `D:19650801120000Z` -> `1965-08-01`.
fn date_from_pdf(s: &str) -> Option<String> {
    let digits: String = s
        .trim()
        .trim_start_matches("D:")
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    match digits.len() {
        4..=5 => Some(digits[..4].to_owned()),
        6..=7 => Some(format!("{}-{}", &digits[..4], &digits[4..6])),
        n if n >= 8 => Some(format!(
            "{}-{}-{}",
            &digits[..4],
            &digits[4..6],
            &digits[6..8]
        )),
        _ => None,
    }
}

fn encode(s: &str) -> Object {
    let bytes = if s.is_ascii() {
        s.as_bytes().to_vec()
    } else {
        let mut b = vec![0xFE, 0xFF];
        for u in s.encode_utf16() {
            b.extend_from_slice(&u.to_be_bytes());
        }
        b
    };
    Object::String(bytes, StringFormat::Literal)
}

fn info_dict(doc: &Document) -> Option<&Dictionary> {
    match doc.trailer.get(b"Info").ok()? {
        Object::Reference(id) => doc.get_dictionary(*id).ok(),
        Object::Dictionary(d) => Some(d),
        _ => None,
    }
}

fn info_dict_mut(doc: &mut Document) -> Result<&mut Dictionary> {
    let reference = match doc.trailer.get(b"Info") {
        Ok(Object::Reference(id)) => Some(*id),
        Ok(Object::Dictionary(_)) => None,
        _ => {
            let id = doc.add_object(Dictionary::new());
            doc.trailer.set("Info", Object::Reference(id));
            Some(id)
        }
    };
    match reference {
        Some(id) => doc
            .get_dictionary_mut(id)
            .map_err(|e| Error::Xml(e.to_string())),
        None => match doc.trailer.get_mut(b"Info") {
            Ok(Object::Dictionary(d)) => Ok(d),
            _ => Err(Error::Xml("PDF Info dictionary not writable".into())),
        },
    }
}

fn text(dict: &Dictionary, key: &[u8]) -> Option<String> {
    match dict.get(key).ok()? {
        Object::String(b, _) => clean(&decode_pdf_string(b)),
        _ => None,
    }
}

fn fields_of(doc: &Document) -> PdfFields {
    let mut f = PdfFields::default();
    if let Some(info) = info_dict(doc) {
        f.title = text(info, b"Title");
        f.authors = text(info, b"Author")
            .map(|a| {
                a.split([',', ';', '&'])
                    .filter_map(clean)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        f.description = text(info, b"Subject");
        f.publisher = text(info, b"Publisher");
        f.published_at = text(info, b"CreationDate").and_then(|d| date_from_pdf(&d));
        f.series = text(info, b"Series");
        f.series_index = text(info, b"SeriesIndex").and_then(|s| s.parse().ok());
    }
    if let Ok(catalog) = doc.catalog() {
        f.language = text(catalog, b"Lang");
    }
    f
}

/// Read our fields from a PDF; `None` when it cannot be parsed or is encrypted.
pub(crate) fn read_fields(path: &Path) -> Option<PdfFields> {
    let doc = Document::load(path).ok()?;
    (!doc.is_encrypted()).then(|| fields_of(&doc))
}

fn desired(edit: &BookEdit, current: &PdfFields) -> PdfFields {
    PdfFields {
        title: clean(&edit.title),
        authors: edit.authors.iter().filter_map(|a| clean(a)).collect(),
        description: edit.description.as_deref().and_then(clean),
        publisher: edit.publisher.as_deref().and_then(clean),
        // A date we cannot express in PDF leaves the file's own date alone.
        published_at: match edit.published_at.as_deref().and_then(clean) {
            Some(d) => date_to_pdf(&d)
                .and_then(|p| date_from_pdf(&p))
                .or_else(|| current.published_at.clone()),
            None => None,
        },
        language: edit.language.as_deref().and_then(clean),
        series: edit.series.as_deref().and_then(clean),
        series_index: edit.series_index,
    }
}

fn put(dict: &mut Dictionary, key: &str, value: Option<&str>) {
    match value {
        Some(v) => dict.set(key, encode(v)),
        None => {
            dict.remove(key.as_bytes());
        }
    }
}

/// Write `edit` into the PDF at `path`. Returns `false` when the file already
/// contained that metadata (and was therefore left untouched).
pub fn write_pdf_meta(path: &Path, edit: &BookEdit) -> Result<bool> {
    let invalid = |reason: String| Error::Invalid {
        path: path.to_owned(),
        reason,
    };
    let mut doc = Document::load(path).map_err(|e| invalid(e.to_string()))?;
    if doc.is_encrypted() {
        return Err(invalid("encrypted PDFs cannot be edited".into()));
    }
    let current = fields_of(&doc);
    let want = desired(edit, &current);
    if current == want {
        return Ok(false);
    }

    let authors = (!want.authors.is_empty()).then(|| want.authors.join("; "));
    let index = want.series_index.map(number);
    let date = want.published_at.as_deref().and_then(date_to_pdf);
    {
        let info = info_dict_mut(&mut doc)?;
        put(info, "Title", want.title.as_deref());
        put(info, "Author", authors.as_deref());
        put(info, "Subject", want.description.as_deref());
        put(info, "Publisher", want.publisher.as_deref());
        put(info, "CreationDate", date.as_deref());
        put(info, "Series", want.series.as_deref());
        put(info, "SeriesIndex", index.as_deref());
    }
    {
        let catalog = doc.catalog_mut().map_err(|e| invalid(e.to_string()))?;
        put(catalog, "Lang", want.language.as_deref());
    }

    let tmp = path.with_extension("pdf.calibrs-tmp");
    let result = (|| -> Result<()> {
        doc.save(&tmp).map_err(|e| invalid(e.to_string()))?;
        match read_fields(&tmp) {
            Some(check) if check == want => {}
            _ => return Err(invalid("metadata check failed after rewrite".into())),
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result.map(|()| true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::pdf::tests::minimal_pdf;

    fn edit() -> BookEdit {
        BookEdit {
            title: "Dune Édition".into(),
            authors: vec!["Frank Herbert".into(), "Brian Herbert".into()],
            series: Some("Dune".into()),
            series_index: Some(1.5),
            description: Some("Sand".into()),
            language: Some("fr".into()),
            publisher: Some("Chilton".into()),
            published_at: Some("1965-08-01".into()),
        }
    }

    #[test]
    fn dates_roundtrip() {
        assert_eq!(date_to_pdf("1965-08-01").as_deref(), Some("D:19650801"));
        assert_eq!(date_to_pdf("1965-08").as_deref(), Some("D:196508"));
        assert_eq!(date_to_pdf("1965").as_deref(), Some("D:1965"));
        assert_eq!(
            date_to_pdf("1965-08-01T10:00:00Z").as_deref(),
            Some("D:19650801")
        );
        assert_eq!(date_to_pdf("sometime"), None);
        assert_eq!(
            date_from_pdf("D:19650801120000Z").as_deref(),
            Some("1965-08-01")
        );
        assert_eq!(date_from_pdf("D:1965").as_deref(), Some("1965"));
    }

    #[test]
    fn writes_and_reads_back_every_field() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("doc.pdf");
        std::fs::write(&path, minimal_pdf()).unwrap();

        assert!(write_pdf_meta(&path, &edit()).unwrap());
        let f = read_fields(&path).unwrap();
        assert_eq!(f.title.as_deref(), Some("Dune Édition"));
        assert_eq!(f.authors, ["Frank Herbert", "Brian Herbert"]);
        assert_eq!(f.series.as_deref(), Some("Dune"));
        assert_eq!(f.series_index, Some(1.5));
        assert_eq!(f.language.as_deref(), Some("fr"));
        assert_eq!(f.publisher.as_deref(), Some("Chilton"));
        assert_eq!(f.published_at.as_deref(), Some("1965-08-01"));

        // The full extractor (hayro) still opens the file and agrees.
        let ex = crate::metadata::pdf::extract(&path).unwrap();
        assert_eq!(ex.meta.title.as_deref(), Some("Dune Édition"));
        assert_eq!(ex.meta.series.as_deref(), Some("Dune"));
        assert!(ex.cover.is_some());

        // Same edit again: nothing to do.
        assert!(!write_pdf_meta(&path, &edit()).unwrap());
    }

    #[test]
    fn clearing_fields_removes_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("doc.pdf");
        std::fs::write(&path, minimal_pdf()).unwrap();
        write_pdf_meta(&path, &edit()).unwrap();
        let cleared = BookEdit {
            title: "Dune".into(),
            ..Default::default()
        };
        assert!(write_pdf_meta(&path, &cleared).unwrap());
        let f = read_fields(&path).unwrap();
        assert!(f.series.is_none() && f.language.is_none() && f.authors.is_empty());
    }

    #[test]
    fn garbage_is_an_error_and_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad.pdf");
        std::fs::write(&path, b"not a pdf").unwrap();
        assert!(write_pdf_meta(&path, &edit()).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"not a pdf");
        assert!(!dir.path().join("bad.pdf.calibrs-tmp").exists());
    }
}
