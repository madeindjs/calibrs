//! Write user edited metadata back into an EPUB's OPF package document.
//!
//! The OPF text is patched in place (byte-range splicing guided by roxmltree)
//! so everything we do not touch is preserved verbatim. The archive is then
//! rewritten with all other entries copied raw, and swapped in atomically.

use super::epub::{self, parse_opf, read_entry, rootfile};
use crate::model::BookEdit;
use crate::{Error, Result};
use std::io::Write;
use std::ops::Range;
use std::path::Path;
use zip::write::SimpleFileOptions;

const DC_NS: &str = "http://purl.org/dc/elements/1.1/";
const OPF_NS: &str = "http://www.idpf.org/2007/opf";

pub(crate) fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn format_index(i: f32) -> String {
    if i.fract() == 0.0 {
        format!("{i:.1}")
    } else {
        i.to_string()
    }
}

fn clean(s: &str) -> Option<&str> {
    let s = s.trim();
    (!s.is_empty()).then_some(s)
}

/// Patch an OPF document. Returns `None` when nothing needs to change.
pub(crate) fn patch_opf(xml: &str, edit: &BookEdit) -> Result<Option<String>> {
    let (current, _) = parse_opf(xml, "")?;
    let doc = roxmltree::Document::parse(xml)?;
    let metadata = doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "metadata")
        .ok_or_else(|| Error::Xml("OPF without metadata".into()))?;

    let ns_prefix = |uri: &str| -> Option<String> {
        metadata
            .namespaces()
            .find(|ns| ns.uri() == uri)
            .map(|ns| ns.name().unwrap_or("").to_owned())
    };
    let dc = match ns_prefix(DC_NS) {
        Some(p) if !p.is_empty() => format!("{p}:"),
        Some(_) => String::new(),
        None => "dc:".to_owned(),
    };
    let opf_role = match ns_prefix(OPF_NS) {
        Some(p) if !p.is_empty() => format!(" {p}:role=\"aut\""),
        _ => String::new(),
    };

    let el = |name: &str| {
        let name = name.to_owned();
        move |n: &roxmltree::Node| n.is_element() && n.tag_name().name() == name
    };
    let children: Vec<_> = metadata.children().filter(|n| n.is_element()).collect();

    // (range to replace, replacement)
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut inserts: Vec<String> = Vec::new();

    // Replace the first node with `new` (if any) and drop the other ones.
    let mut replace_all =
        |nodes: Vec<roxmltree::Node>, new: Vec<String>, inserts: &mut Vec<String>| {
            let mut new = new.into_iter();
            for node in &nodes {
                edits.push((node.range(), new.next().unwrap_or_default()));
            }
            // More new values than existing nodes: append the rest.
            inserts.extend(new);
        };

    // Title
    let title = edit.title.trim();
    if !title.is_empty() && current.title.as_deref() != Some(title) {
        let nodes: Vec<_> = children
            .iter()
            .copied()
            .filter(el("title"))
            .take(1)
            .collect();
        replace_all(
            nodes,
            vec![format!("<{dc}title>{}</{dc}title>", escape(title))],
            &mut inserts,
        );
    }

    // Authors
    let authors: Vec<&str> = edit.authors.iter().filter_map(|a| clean(a)).collect();
    if authors
        != current
            .authors
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
    {
        let nodes: Vec<_> = children.iter().copied().filter(el("creator")).collect();
        let new = authors
            .iter()
            .map(|a| format!("<{dc}creator{opf_role}>{}</{dc}creator>", escape(a)))
            .collect();
        replace_all(nodes, new, &mut inserts);
    }

    // Description (stored stripped of HTML: only touch it when it changed)
    let description = edit.description.as_deref().and_then(clean);
    if description != current.description.as_deref() {
        let nodes: Vec<_> = children
            .iter()
            .copied()
            .filter(el("description"))
            .take(1)
            .collect();
        let new = description
            .map(|d| vec![format!("<{dc}description>{}</{dc}description>", escape(d))])
            .unwrap_or_default();
        replace_all(nodes, new, &mut inserts);
    }

    // Language, publisher, date: plain dc elements (first occurrence only).
    let simple = [
        (
            "language",
            edit.language.as_deref(),
            current.language.as_deref(),
        ),
        (
            "publisher",
            edit.publisher.as_deref(),
            current.publisher.as_deref(),
        ),
        (
            "date",
            edit.published_at.as_deref(),
            current.published_at.as_deref(),
        ),
    ];
    for (name, new, old) in simple {
        let new = new.and_then(clean);
        if new == old {
            continue;
        }
        let nodes: Vec<_> = children.iter().copied().filter(el(name)).take(1).collect();
        let tag = |v: &str| format!("<{dc}{name}>{}</{dc}{name}>", escape(v));
        replace_all(
            nodes,
            new.map(|v| vec![tag(v)]).unwrap_or_default(),
            &mut inserts,
        );
    }

    // Series: calibre meta tags, plus the EPUB3 collection when present.
    let series = edit.series.as_deref().and_then(clean);
    let index = series.and(edit.series_index);
    if series != current.series.as_deref() || index != current.series_index {
        let named = |name: &'static str| {
            move |n: &roxmltree::Node| {
                n.is_element() && n.tag_name().name() == "meta" && n.attribute("name") == Some(name)
            }
        };
        let nodes: Vec<_> = children
            .iter()
            .copied()
            .filter(named("calibre:series"))
            .collect();
        let new = series
            .map(|s| {
                vec![format!(
                    "<meta name=\"calibre:series\" content=\"{}\"/>",
                    escape(s)
                )]
            })
            .unwrap_or_default();
        replace_all(nodes, new, &mut inserts);

        let nodes: Vec<_> = children
            .iter()
            .copied()
            .filter(named("calibre:series_index"))
            .collect();
        let new = index
            .map(|i| {
                vec![format!(
                    "<meta name=\"calibre:series_index\" content=\"{}\"/>",
                    format_index(i)
                )]
            })
            .unwrap_or_default();
        replace_all(nodes, new, &mut inserts);

        // EPUB3 collection: update it in place if the file already uses one.
        let collection = children.iter().copied().find(|n| {
            n.tag_name().name() == "meta"
                && n.attribute("property") == Some("belongs-to-collection")
        });
        if let Some(col) = collection {
            let id = col.attribute("id");
            let refines = |prop: &'static str| {
                children.iter().copied().find(move |n| {
                    n.tag_name().name() == "meta"
                        && n.attribute("property") == Some(prop)
                        && id.is_some_and(|id| {
                            n.attribute("refines").map(|r| r.trim_start_matches('#')) == Some(id)
                        })
                })
            };
            match series {
                Some(name) => {
                    let id_attr = id
                        .map(|i| format!(" id=\"{}\"", escape(i)))
                        .unwrap_or_default();
                    edits.push((
                        col.range(),
                        format!(
                            "<meta property=\"belongs-to-collection\"{id_attr}>{}</meta>",
                            escape(name)
                        ),
                    ));
                    if let (Some(id), Some(pos)) = (id, refines("group-position")) {
                        edits.push((
                            pos.range(),
                            index
                                .map(|i| {
                                    format!(
                                        "<meta refines=\"#{}\" property=\"group-position\">{}</meta>",
                                        escape(id),
                                        format_index(i).trim_end_matches(".0")
                                    )
                                })
                                .unwrap_or_default(),
                        ));
                    }
                }
                None => {
                    edits.push((col.range(), String::new()));
                    for prop in ["collection-type", "group-position"] {
                        if let Some(n) = refines(prop) {
                            edits.push((n.range(), String::new()));
                        }
                    }
                }
            }
        }
    }

    if edits.is_empty() && inserts.is_empty() {
        return Ok(None);
    }

    // New elements go right before the closing </metadata> tag.
    if !inserts.is_empty() {
        let range = metadata.range();
        let close = xml[range.clone()]
            .rfind("</")
            .map(|i| range.start + i)
            .ok_or_else(|| Error::Xml("unterminated metadata".into()))?;
        let text: String = inserts.iter().map(|i| format!("  {i}\n")).collect();
        edits.push((close..close, text));
    }

    edits.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
    let mut out = xml.to_owned();
    for (range, text) in edits {
        out.replace_range(range, &text);
    }
    Ok(Some(out))
}

/// Write `edit` into the EPUB at `path`. Returns `false` when the file already
/// contained that metadata (and was therefore left untouched).
pub fn write_epub_meta(path: &Path, edit: &BookEdit) -> Result<bool> {
    let mut zip = super::open_zip(path)?;
    let container =
        String::from_utf8_lossy(&read_entry(&mut zip, "META-INF/container.xml")?).into_owned();
    let opf_path = rootfile(&container)?;
    let opf = String::from_utf8_lossy(&read_entry(&mut zip, &opf_path)?).into_owned();
    let Some(patched) = patch_opf(&opf, edit)? else {
        return Ok(false);
    };

    let expected = edit.title.trim().to_owned();
    rewrite_archive(path, &mut zip, &opf_path, &patched, &[], &[], |check| {
        if !expected.is_empty() && check.meta.title.as_deref() != Some(expected.as_str()) {
            return Err(Error::Invalid {
                path: path.to_owned(),
                reason: "metadata check failed after rewrite".into(),
            });
        }
        Ok(())
    })
    .map(|()| true)
}

/// Rewrite the archive at `path` with `opf_path` replaced by `opf` and `extra`
/// entries appended; every other entry is copied raw. The result is read back
/// and passed to `verify` before it atomically replaces the original.
pub(crate) fn rewrite_archive(
    path: &Path,
    zip: &mut super::Zip,
    opf_path: &str,
    opf: &str,
    extra: &[(String, Vec<u8>)],
    skip: &[String],
    verify: impl FnOnce(&super::Extracted) -> Result<()>,
) -> Result<()> {
    rewrite_zip(path, zip, opf_path, opf, extra, skip, |tmp| {
        verify(&epub::extract(tmp)?)
    })
}

/// Format-agnostic core of [`rewrite_archive`]: `verify` gets the path of the
/// freshly written archive.
pub(crate) fn rewrite_zip(
    path: &Path,
    zip: &mut super::Zip,
    replace_name: &str,
    replace_with: &str,
    extra: &[(String, Vec<u8>)],
    skip: &[String],
    verify: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!(".{file_name}.calibrs-tmp"));
    let result = (|| -> Result<()> {
        let started = std::time::Instant::now();
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let mut out = zip::ZipWriter::new(std::io::BufWriter::with_capacity(
            super::IO_BUFFER,
            std::fs::File::create(&tmp)?,
        ));
        for i in 0..zip.len() {
            let entry = zip.by_index_raw(i)?;
            if entry.name().is_ok_and(|n| n == replace_name) {
                drop(entry);
                out.start_file(replace_name, options)?;
                out.write_all(replace_with.as_bytes())?;
            } else if entry.name().is_ok_and(|n| skip.iter().any(|s| s == &*n)) {
                continue;
            } else {
                out.raw_copy_file(entry)?;
            }
        }
        for (name, data) in extra {
            out.start_file(name.as_str(), options)?;
            out.write_all(data)?;
        }
        let file = out.finish()?.into_inner().map_err(|e| e.into_error())?;
        crate::sync::sync_file(&file)?;
        drop(file);
        let written = started.elapsed();

        // Never replace the original with something we cannot read back.
        verify(&tmp)?;
        let verified = started.elapsed();
        copy_permissions(path, &tmp)?;
        std::fs::rename(&tmp, path)?;
        tracing::debug!(
            "rewrote {}: copy {written:.1?}, verify {:.1?}, replace {:.1?}",
            path.display(),
            verified - written,
            started.elapsed() - verified
        );
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Give `to` the permissions of `from`. Network mounts such as GVFS (SMB
/// shares on Linux) refuse `chmod` with `EOPNOTSUPP`; the server decides the
/// permissions there anyway, so skip it instead of failing the save.
fn copy_permissions(from: &Path, to: &Path) -> Result<()> {
    match std::fs::set_permissions(to, std::fs::metadata(from)?.permissions()) {
        Err(e) if is_unsupported(&e) => {
            tracing::debug!("not copying permissions to {}: {e}", to.display());
            Ok(())
        }
        result => Ok(result?),
    }
}

fn is_unsupported(e: &std::io::Error) -> bool {
    #[cfg(unix)]
    // Equal on Linux, distinct on macOS.
    if matches!(e.raw_os_error(), Some(c) if c == libc::EOPNOTSUPP || c == libc::ENOTSUP) {
        return true;
    }
    e.kind() == std::io::ErrorKind::Unsupported
}

/// Patch the OPF of an EPUB held in memory (e.g. one just generated), copying
/// every other entry raw. Returns the archive unchanged if nothing differs.
pub(crate) fn patch_epub_bytes(epub: &[u8], edit: &BookEdit) -> Result<Vec<u8>> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(epub))?;
    let container =
        String::from_utf8_lossy(&read_entry(&mut zip, "META-INF/container.xml")?).into_owned();
    let opf_path = rootfile(&container)?;
    let opf = String::from_utf8_lossy(&read_entry(&mut zip, &opf_path)?).into_owned();
    let Some(patched) = patch_opf(&opf, edit)? else {
        return Ok(epub.to_vec());
    };
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i)?;
        if entry.name().is_ok_and(|n| n == opf_path) {
            drop(entry);
            out.start_file(opf_path.as_str(), options)?;
            out.write_all(patched.as_bytes())?;
        } else {
            out.raw_copy_file(entry)?;
        }
    }
    Ok(out.finish()?.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::testutil::write_zip;

    const OPF2: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:opf="http://www.idpf.org/2007/opf">
    <dc:title>The Fellowship</dc:title>
    <dc:creator opf:role="aut">Tolkien</dc:creator>
    <dc:creator opf:role="aut">Someone</dc:creator>
    <dc:language>en</dc:language>
    <meta name="calibre:series" content="LOTR"/>
    <meta name="calibre:series_index" content="1.0"/>
  </metadata>
  <manifest/>
</package>"#;

    const OPF3: &str = r##"<package xmlns="http://www.idpf.org/2007/opf" version="3.0">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>Dune Messiah</dc:title>
    <dc:creator>Frank Herbert</dc:creator>
    <meta property="belongs-to-collection" id="c01">Dune</meta>
    <meta refines="#c01" property="collection-type">series</meta>
    <meta refines="#c01" property="group-position">2</meta>
  </metadata>
</package>"##;

    const CONTAINER: &[u8] = br#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#;

    fn edit(title: &str, authors: &[&str], series: Option<&str>, idx: Option<f32>) -> BookEdit {
        BookEdit {
            title: title.into(),
            authors: authors.iter().map(|s| s.to_string()).collect(),
            series: series.map(str::to_owned),
            series_index: idx,
            language: Some("en".into()), // as in the OPF fixtures
            ..Default::default()
        }
    }

    fn roundtrip(opf: &str, e: &BookEdit) -> crate::model::BookMeta {
        let patched = patch_opf(opf, e).unwrap().unwrap();
        parse_opf(&patched, "").unwrap().0
    }

    #[test]
    fn unchanged_metadata_is_a_noop() {
        let e = edit(
            "The Fellowship",
            &["Tolkien", "Someone"],
            Some("LOTR"),
            Some(1.0),
        );
        assert!(patch_opf(OPF2, &e).unwrap().is_none());
    }

    #[test]
    fn opf2_fields_are_rewritten() {
        let m = roundtrip(
            OPF2,
            &edit(
                "Fellowship & Co",
                &["J. R. R. Tolkien"],
                Some("The Lord of the Rings"),
                Some(1.5),
            ),
        );
        assert_eq!(m.title.as_deref(), Some("Fellowship & Co"));
        assert_eq!(m.authors, ["J. R. R. Tolkien"]);
        assert_eq!(m.series.as_deref(), Some("The Lord of the Rings"));
        assert_eq!(m.series_index, Some(1.5));
        assert_eq!(m.language.as_deref(), Some("en"));
    }

    #[test]
    fn series_can_be_added_and_removed() {
        let no_series = OPF2
            .lines()
            .filter(|l| !l.contains("calibre:"))
            .collect::<Vec<_>>()
            .join("\n");
        let m = roundtrip(
            &no_series,
            &edit(
                "The Fellowship",
                &["Tolkien", "Someone"],
                Some("New"),
                Some(3.0),
            ),
        );
        assert_eq!(m.series.as_deref(), Some("New"));
        assert_eq!(m.series_index, Some(3.0));

        let m = roundtrip(
            OPF2,
            &edit("The Fellowship", &["Tolkien", "Someone"], None, Some(3.0)),
        );
        assert_eq!(m.series, None);
        assert_eq!(m.series_index, None);
    }

    #[test]
    fn language_publisher_and_date_are_written() {
        let mut e = edit(
            "The Fellowship",
            &["Tolkien", "Someone"],
            Some("LOTR"),
            Some(1.0),
        );
        e.language = Some("fr".into());
        e.publisher = Some("Allen & Unwin".into());
        e.published_at = Some("1954".into());
        let m = roundtrip(OPF2, &e);
        assert_eq!(m.language.as_deref(), Some("fr"));
        assert_eq!(m.publisher.as_deref(), Some("Allen & Unwin"));
        assert_eq!(m.published_at.as_deref(), Some("1954"));
        e.language = None;
        assert_eq!(roundtrip(OPF2, &e).language, None);
    }

    #[test]
    fn more_authors_than_before_are_appended() {
        let m = roundtrip(
            OPF2,
            &edit("The Fellowship", &["A", "B", "C"], Some("LOTR"), Some(1.0)),
        );
        assert_eq!(m.authors, ["A", "B", "C"]);
    }

    #[test]
    fn opf3_collection_is_updated() {
        let patched = patch_opf(
            OPF3,
            &edit(
                "Dune Messiah",
                &["Frank Herbert"],
                Some("Dune Saga"),
                Some(2.0),
            ),
        )
        .unwrap()
        .unwrap();
        assert!(patched.contains(">Dune Saga</meta>"));
        let m = parse_opf(&patched, "").unwrap().0;
        assert_eq!(m.series.as_deref(), Some("Dune Saga"));
        assert_eq!(m.series_index, Some(2.0));

        let m = roundtrip(
            OPF3,
            &edit("Dune Messiah", &["Frank Herbert"], Some("Dune"), Some(3.0)),
        );
        assert_eq!(m.series_index, Some(3.0));
    }

    #[test]
    fn epub_file_is_rewritten_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.epub");
        write_zip(
            &path,
            &[
                ("mimetype", b"application/epub+zip"),
                ("META-INF/container.xml", CONTAINER),
                ("OEBPS/content.opf", OPF2.as_bytes()),
                ("OEBPS/ch1.xhtml", b"<html>hello</html>"),
            ],
        );
        let e = edit("Renamed", &["Tolkien"], Some("Saga"), Some(2.0));
        assert!(write_epub_meta(&path, &e).unwrap());
        assert!(!write_epub_meta(&path, &e).unwrap());

        let meta = epub::extract(&path).unwrap().meta;
        assert_eq!(meta.title.as_deref(), Some("Renamed"));
        assert_eq!(meta.series.as_deref(), Some("Saga"));

        let mut zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        assert_eq!(zip.by_index(0).unwrap().name().unwrap(), "mimetype");
        assert_eq!(
            read_entry(&mut zip, "OEBPS/ch1.xhtml").unwrap(),
            b"<html>hello</html>"
        );
        let leftovers: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(leftovers.len(), 1, "temp file must be cleaned up");
    }
}
