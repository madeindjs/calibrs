//! Write user edited metadata into a CBZ's `ComicInfo.xml`.
//!
//! Like [`super::epub_write`], an existing document is patched in place by
//! byte ranges so unknown elements (`Pages`, `Manga`, …) survive verbatim; a
//! missing one is created. Pages are copied raw into the rewritten archive.

use super::comic::{find_comic_info, parse_comic_info};
use super::epub_write::{escape, rewrite_zip};
use crate::model::BookEdit;
use crate::{Error, Result};
use std::ops::Range;
use std::path::Path;

fn clean(s: &str) -> Option<&str> {
    let s = s.trim();
    (!s.is_empty()).then_some(s)
}

fn format_number(n: f32) -> String {
    if n.fract() == 0.0 {
        format!("{}", n as i64)
    } else {
        n.to_string()
    }
}

/// Split "YYYY[-MM[-DD]]" into its numeric parts.
fn split_date(date: Option<&str>) -> [Option<u32>; 3] {
    let mut parts = date.unwrap_or_default().split('-');
    let mut next = || parts.next().and_then(|p| p.trim().parse().ok());
    [next(), next(), next()]
}

/// Patch (or create) a ComicInfo document. Returns `None` when nothing changes.
pub(crate) fn patch_comic_info(xml: Option<&str>, edit: &BookEdit) -> Result<Option<String>> {
    let current = match xml {
        Some(x) => parse_comic_info(x)?.0,
        None => Default::default(),
    };

    let authors = edit
        .authors
        .iter()
        .filter_map(|a| clean(a))
        .collect::<Vec<_>>()
        .join(", ");
    let series = edit.series.as_deref().and_then(clean);
    let date = edit.published_at.as_deref().and_then(clean);

    // (element, new value, current value). `Number` is the issue number: the
    // series position, which the reader maps to the chapter.
    let number = series.and(edit.series_index);
    let mut fields: Vec<(&str, Option<String>, Option<String>)> = vec![
        (
            "Title",
            clean(&edit.title).map(str::to_owned),
            current.title.clone(),
        ),
        ("Series", series.map(str::to_owned), current.series.clone()),
        (
            "Writer",
            Some(authors).filter(|a| !a.is_empty()),
            Some(current.authors.join(", ")).filter(|a| !a.is_empty()),
        ),
        (
            "Summary",
            edit.description
                .as_deref()
                .and_then(clean)
                .map(str::to_owned),
            current.description.clone(),
        ),
        (
            "Publisher",
            edit.publisher.as_deref().and_then(clean).map(str::to_owned),
            current.publisher.clone(),
        ),
        (
            "LanguageISO",
            edit.language.as_deref().and_then(clean).map(str::to_owned),
            current.language.clone(),
        ),
    ];
    // Only touch Number when the user gave an index: never wipe a chapter we
    // could not have shown them as one.
    if let Some(n) = number {
        if current.chapter != Some(n) {
            fields.push((
                "Number",
                Some(format_number(n)),
                current.chapter.map(format_number),
            ));
        }
    } else if series.is_none() && current.chapter.is_some() && current.series.is_some() {
        fields.push(("Number", None, current.chapter.map(format_number)));
    }
    if date != current.published_at.as_deref() {
        let [y, m, d] = split_date(date);
        let old = split_date(current.published_at.as_deref());
        for (name, new, old) in [
            ("Year", y, old[0]),
            ("Month", m, old[1]),
            ("Day", d, old[2]),
        ] {
            fields.push((name, new.map(|v| v.to_string()), old.map(|v| v.to_string())));
        }
    }
    fields.retain(|(_, new, old)| new != old);
    if fields.is_empty() {
        return Ok(None);
    }

    let element = |name: &str, value: &str| format!("<{name}>{}</{name}>", escape(value));

    let Some(xml) = xml else {
        let body: String = fields
            .iter()
            .filter_map(|(n, v, _)| v.as_deref().map(|v| format!("  {}\n", element(n, v))))
            .collect();
        return Ok(Some(format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ComicInfo xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\">\n{body}</ComicInfo>\n"
        )));
    };

    let doc = roxmltree::Document::parse(xml)?;
    let root = doc.root_element();
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut inserts = String::new();
    for (name, new, _) in &fields {
        let node = root
            .children()
            .find(|n| n.is_element() && n.tag_name().name() == *name);
        match (node, new) {
            (Some(n), Some(v)) => edits.push((n.range(), element(name, v))),
            (Some(n), None) => edits.push((n.range(), String::new())),
            (None, Some(v)) => inserts.push_str(&format!("  {}\n", element(name, v))),
            (None, None) => {}
        }
    }
    if !inserts.is_empty() {
        let range = root.range();
        let text = &xml[range.clone()];
        if let Some(open) = text.strip_suffix("/>") {
            // `<ComicInfo/>`: open it up.
            let name = root.tag_name().name();
            edits.push((range, format!("{open}>\n{inserts}</{name}>")));
        } else {
            let close = text
                .rfind("</")
                .map(|i| range.start + i)
                .ok_or_else(|| Error::Xml("unterminated ComicInfo".into()))?;
            edits.push((close..close, inserts));
        }
    }
    edits.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
    let mut out = xml.to_owned();
    for (range, text) in edits {
        out.replace_range(range, &text);
    }
    Ok(Some(out))
}

/// Write `edit` into the CBZ at `path`. Returns `false` when the file already
/// contained that metadata (and was therefore left untouched).
pub fn write_cbz_meta(path: &Path, edit: &BookEdit) -> Result<bool> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path)?)?;
    let existing = find_comic_info(&mut zip);
    let xml = existing.as_ref().map(|(_, x)| x.as_str());
    let Some(patched) = patch_comic_info(xml, edit)? else {
        return Ok(false);
    };
    let (replace_name, extra) = match &existing {
        Some((name, _)) => (name.as_str(), Vec::new()),
        None => (
            "",
            vec![("ComicInfo.xml".to_owned(), patched.clone().into_bytes())],
        ),
    };
    let expected = parse_comic_info(&patched)?.0;
    rewrite_zip(path, &mut zip, replace_name, &patched, &extra, &[], |tmp| {
        let check = super::comic::extract_cbz(tmp)?;
        if check.meta.title != expected.title || check.meta.series != expected.series {
            return Err(Error::Invalid {
                path: path.to_owned(),
                reason: "metadata check failed after rewrite".into(),
            });
        }
        Ok(())
    })
    .map(|()| true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::comic::extract_cbz;
    use crate::metadata::testutil::{png, write_zip};

    const INFO: &str = r#"<?xml version="1.0"?>
<ComicInfo>
  <Title>Romance Dawn</Title>
  <Series>One Piece</Series>
  <Number>1</Number>
  <Writer>Oda</Writer>
  <Manga>YesAndRightToLeft</Manga>
  <Pages><Page Image="0" Type="FrontCover"/></Pages>
</ComicInfo>"#;

    fn edit(title: &str, series: Option<&str>, idx: Option<f32>) -> BookEdit {
        BookEdit {
            title: title.into(),
            authors: vec!["Oda".into()],
            series: series.map(str::to_owned),
            series_index: idx,
            ..Default::default()
        }
    }

    #[test]
    fn unchanged_is_a_noop() {
        assert_eq!(
            patch_comic_info(
                Some(INFO),
                &edit("Romance Dawn", Some("One Piece"), Some(1.0))
            )
            .unwrap(),
            None
        );
    }

    #[test]
    fn patches_in_place_and_keeps_unknown_elements() {
        let out = patch_comic_info(Some(INFO), &edit("Romance Dawn", Some("OP"), Some(2.0)))
            .unwrap()
            .unwrap();
        assert!(out.contains("<Series>OP</Series>"));
        assert!(out.contains("<Number>2</Number>"));
        assert!(out.contains("<Manga>YesAndRightToLeft</Manga>"));
        assert!(out.contains(r#"<Page Image="0" Type="FrontCover"/>"#));
    }

    #[test]
    fn inserts_missing_and_removes_cleared() {
        let mut e = edit("Romance Dawn", None, None);
        e.publisher = Some("Shueisha & Co".into());
        e.published_at = Some("1997-12".into());
        let out = patch_comic_info(Some(INFO), &e).unwrap().unwrap();
        assert!(!out.contains("<Series>"));
        assert!(out.contains("<Publisher>Shueisha &amp; Co</Publisher>"));
        let (m, _) = parse_comic_info(&out).unwrap();
        assert_eq!(m.series, None);
        assert_eq!(m.published_at.as_deref(), Some("1997-12"));
    }

    #[test]
    fn creates_document_from_scratch() {
        let out = patch_comic_info(None, &edit("Vol 1", Some("Akira"), Some(1.0)))
            .unwrap()
            .unwrap();
        let (m, _) = parse_comic_info(&out).unwrap();
        assert_eq!(m.series.as_deref(), Some("Akira"));
        assert_eq!(m.title.as_deref(), Some("Vol 1"));
        assert_eq!(m.chapter, Some(1.0));
    }

    #[test]
    fn writes_new_comic_info_into_cbz() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.cbz");
        let (p0, p1) = (png([0, 0, 0]), png([1, 1, 1]));
        write_zip(&path, &[("001.png", &p0), ("002.png", &p1)]);
        assert!(write_cbz_meta(&path, &edit("Vol 1", Some("Akira"), None)).unwrap());
        let ex = extract_cbz(&path).unwrap();
        assert_eq!(ex.meta.series.as_deref(), Some("Akira"));
        assert_eq!(ex.cover, Some(p0));
        assert_eq!(ex.meta.page_count, Some(2));
        // second save is a no-op
        assert!(!write_cbz_meta(&path, &edit("Vol 1", Some("Akira"), None)).unwrap());
    }

    #[test]
    fn updates_existing_comic_info_in_subfolder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.cbz");
        let p0 = png([0, 0, 0]);
        write_zip(
            &path,
            &[("s/ComicInfo.xml", INFO.as_bytes()), ("s/0.png", &p0)],
        );
        assert!(
            write_cbz_meta(&path, &edit("Romance Dawn", Some("One Piece 2"), Some(1.0))).unwrap()
        );
        let ex = extract_cbz(&path).unwrap();
        assert_eq!(ex.meta.series.as_deref(), Some("One Piece 2"));
        assert_eq!(ex.cover, Some(p0));
    }
}
