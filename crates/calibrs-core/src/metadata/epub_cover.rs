//! Replace the cover image of an EPUB.
//!
//! The new image is stored as a fresh archive entry and the manifest item of
//! the current cover (or a new one) is pointed at it; the old image entry is
//! dropped. Like [`super::epub_write`], the OPF is patched by byte ranges.

use super::epub::{parse_opf, read_entry, resolve, rootfile};
use super::epub_write::{escape, rewrite_archive};
use crate::{Error, Result};
use image::ImageFormat;
use std::path::Path;

const COVER_ID: &str = "calibrs-cover";

/// Keep JPEG, PNG and GIF as they are; anything else becomes a PNG, since
/// those are the only image types every EPUB reader must support.
fn normalize(bytes: &[u8]) -> Result<(Vec<u8>, &'static str, &'static str)> {
    match image::guess_format(bytes)? {
        ImageFormat::Jpeg => Ok((bytes.to_vec(), "jpg", "image/jpeg")),
        ImageFormat::Png => Ok((bytes.to_vec(), "png", "image/png")),
        ImageFormat::Gif => Ok((bytes.to_vec(), "gif", "image/gif")),
        _ => {
            let img = image::load_from_memory(bytes)?;
            let mut out = std::io::Cursor::new(Vec::new());
            img.write_to(&mut out, ImageFormat::Png)?;
            Ok((out.into_inner(), "png", "image/png"))
        }
    }
}

struct Patched {
    opf: String,
    /// Zip path of the new image.
    entry: String,
    /// Zip path of the image it replaces.
    old: Option<String>,
}

fn patch_opf(xml: &str, opf_path: &str, ext: &str, media_type: &str) -> Result<Patched> {
    let doc = roxmltree::Document::parse(xml)?;
    let find = |name: &str| {
        doc.descendants()
            .find(|n| n.is_element() && n.tag_name().name() == name)
    };
    let manifest = find("manifest").ok_or_else(|| Error::Xml("OPF without manifest".into()))?;
    let metadata = find("metadata").ok_or_else(|| Error::Xml("OPF without metadata".into()))?;
    let items: Vec<_> = manifest
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "item")
        .collect();
    let meta_cover = metadata.children().find(|n| {
        n.is_element() && n.tag_name().name() == "meta" && n.attribute("name") == Some("cover")
    });
    let current = items
        .iter()
        .find(|i| {
            i.attribute("properties")
                .is_some_and(|p| p.split_whitespace().any(|p| p == "cover-image"))
        })
        .or_else(|| {
            let id = meta_cover?.attribute("content")?;
            items.iter().find(|i| i.attribute("id") == Some(id))
        });

    let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    let (entry, old) = match current {
        Some(item) => {
            let old_href = item.attribute("href").unwrap_or_default();
            let dir = old_href.rsplit_once('/').map_or("", |(d, _)| d);
            let href = if dir.is_empty() {
                format!("{COVER_ID}.{ext}")
            } else {
                format!("{dir}/{COVER_ID}.{ext}")
            };
            let mut attrs = format!(
                " id=\"{}\" href=\"{}\" media-type=\"{media_type}\"",
                escape(item.attribute("id").unwrap_or(COVER_ID)),
                escape(&href)
            );
            if let Some(p) = item.attribute("properties") {
                attrs.push_str(&format!(" properties=\"{}\"", escape(p)));
            }
            edits.push((item.range(), format!("<item{attrs}/>")));
            (resolve(opf_path, &href), Some(resolve(opf_path, old_href)))
        }
        None => {
            let href = format!("images/{COVER_ID}.{ext}");
            let version3 = doc
                .root_element()
                .attribute("version")
                .is_some_and(|v| v.starts_with('3'));
            let props = if version3 {
                " properties=\"cover-image\""
            } else {
                ""
            };
            let close = |n: roxmltree::Node, tag: &str| {
                xml[n.range()]
                    .rfind("</")
                    .map(|i| n.range().start + i)
                    .ok_or_else(|| Error::Xml(format!("unterminated {tag}")))
            };
            let at = close(manifest, "manifest")?;
            edits.push((
                at..at,
                format!(
                    "  <item id=\"{COVER_ID}\" href=\"{href}\" media-type=\"{media_type}\"{props}/>\n"
                ),
            ));
            if meta_cover.is_none() {
                let at = close(metadata, "metadata")?;
                edits.push((
                    at..at,
                    format!("  <meta name=\"cover\" content=\"{COVER_ID}\"/>\n"),
                ));
            }
            (resolve(opf_path, &href), None)
        }
    };

    edits.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
    let mut opf = xml.to_owned();
    for (range, text) in edits {
        opf.replace_range(range, &text);
    }
    Ok(Patched { opf, entry, old })
}

/// Replace the cover of the EPUB at `path` with the image in `bytes`.
pub fn write_epub_cover(path: &Path, bytes: &[u8]) -> Result<()> {
    let (data, ext, media_type) = normalize(bytes)?;
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path)?)?;
    let container =
        String::from_utf8_lossy(&read_entry(&mut zip, "META-INF/container.xml")?).into_owned();
    let opf_path = rootfile(&container)?;
    let opf = String::from_utf8_lossy(&read_entry(&mut zip, &opf_path)?).into_owned();
    let patched = patch_opf(&opf, &opf_path, ext, media_type)?;

    let title = parse_opf(&opf, &opf_path)?.0.title;
    let skip: Vec<String> = patched.old.into_iter().collect();
    let expected = data.clone();
    rewrite_archive(
        path,
        &mut zip,
        &opf_path,
        &patched.opf,
        &[(patched.entry, data)],
        &skip,
        |check| {
            if check.meta.title != title || check.cover.as_deref() != Some(expected.as_slice()) {
                return Err(Error::Invalid {
                    path: path.to_owned(),
                    reason: "cover check failed after rewrite".into(),
                });
            }
            Ok(())
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::epub;
    use crate::metadata::testutil::write_zip;

    const CONTAINER: &[u8] = br#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#;

    const WITH_COVER: &str = r#"<package xmlns="http://www.idpf.org/2007/opf" version="2.0">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>T</dc:title>
    <meta name="cover" content="c"/>
  </metadata>
  <manifest>
    <item id="c" href="img/old.jpg" media-type="image/jpeg"/>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
</package>"#;

    const NO_COVER: &str = r#"<package xmlns="http://www.idpf.org/2007/opf" version="3.0">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>T</dc:title>
  </metadata>
  <manifest>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
</package>"#;

    fn png(rgb: [u8; 3]) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(4, 4, image::Rgb(rgb));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn make(dir: &Path, opf: &str, files: &[(&str, Vec<u8>)]) -> std::path::PathBuf {
        let path = dir.join("b.epub");
        let mut entries: Vec<(&str, &[u8])> = vec![
            ("mimetype", b"application/epub+zip"),
            ("META-INF/container.xml", CONTAINER),
            ("OEBPS/content.opf", opf.as_bytes()),
        ];
        entries.extend(files.iter().map(|(n, b)| (*n, b.as_slice())));
        write_zip(&path, &entries);
        path
    }

    #[test]
    fn existing_cover_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = make(
            dir.path(),
            WITH_COVER,
            &[("OEBPS/img/old.jpg", vec![1, 2, 3])],
        );
        let new = png([200, 10, 10]);
        write_epub_cover(&path, &new).unwrap();

        assert_eq!(epub::extract(&path).unwrap().cover, Some(new));
        let zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let names: Vec<String> = zip
            .file_names()
            .filter_map(|n| n.ok().map(|n| n.into_owned()))
            .collect();
        assert!(!names.iter().any(|n| n == "OEBPS/img/old.jpg"));
        assert!(names.iter().any(|n| n == "OEBPS/img/calibrs-cover.png"));
    }

    #[test]
    fn missing_cover_is_added() {
        let dir = tempfile::tempdir().unwrap();
        let path = make(dir.path(), NO_COVER, &[]);
        let new = png([10, 200, 10]);
        write_epub_cover(&path, &new).unwrap();
        assert_eq!(epub::extract(&path).unwrap().cover, Some(new));

        let mut zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let opf = String::from_utf8(read_entry(&mut zip, "OEBPS/content.opf").unwrap()).unwrap();
        assert!(opf.contains("properties=\"cover-image\""));
    }
}
