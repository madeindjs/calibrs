//! EPUB (2 and 3) metadata: container.xml -> OPF package document.

use super::{Extracted, is_image_name, non_empty, strip_html};
use crate::model::BookMeta;
use crate::{Error, Result};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

struct ManifestItem {
    href: String,
    media_type: String,
    properties: String,
}

pub(crate) fn read_entry<R: Read + std::io::Seek>(
    zip: &mut zip::ZipArchive<R>,
    name: &str,
) -> Result<Vec<u8>> {
    let mut f = zip.by_name(name)?;
    let mut buf = Vec::with_capacity(f.size() as usize);
    f.read_to_end(&mut buf)?;
    Ok(buf)
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(b) = u8::from_str_radix(hex, 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Resolve `href` relative to the directory of the OPF file inside the zip.
pub(crate) fn resolve(opf_path: &str, href: &str) -> String {
    let href = percent_decode(href.split('#').next().unwrap_or(href));
    let mut parts: Vec<&str> = match opf_path.rsplit_once('/') {
        Some((dir, _)) => dir.split('/').collect(),
        None => Vec::new(),
    };
    for seg in href.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

pub(crate) fn rootfile(container: &str) -> Result<String> {
    let doc = roxmltree::Document::parse(container)?;
    doc.descendants()
        .find(|n| n.has_tag_name("rootfile"))
        .and_then(|n| n.attribute("full-path"))
        .map(str::to_owned)
        .ok_or_else(|| Error::Xml("container.xml without rootfile".into()))
}

/// Parsed OPF: metadata plus the zip path of the cover image, if any.
pub(crate) fn parse_opf(xml: &str, opf_path: &str) -> Result<(BookMeta, Option<String>)> {
    let doc = roxmltree::Document::parse(xml)?;
    let mut meta = BookMeta {
        epub_version: doc.root_element().attribute("version").and_then(non_empty),
        ..Default::default()
    };
    let mut cover_id: Option<String> = None;
    let mut collection: Option<(Option<String>, String)> = None; // (id, name)
    let mut refines: HashMap<String, Vec<(String, String)>> = HashMap::new();
    let mut manifest: HashMap<String, ManifestItem> = HashMap::new();
    let mut manifest_order: Vec<String> = Vec::new();

    for node in doc.descendants().filter(|n| n.is_element()) {
        let text = || node.text().and_then(non_empty);
        match node.tag_name().name() {
            "title" if meta.title.is_none() => meta.title = text(),
            "creator" => meta.authors.extend(text()),
            "description" if meta.description.is_none() => {
                meta.description = node.text().map(strip_html).filter(|d| !d.is_empty())
            }
            "language" if meta.language.is_none() => meta.language = text(),
            "publisher" if meta.publisher.is_none() => meta.publisher = text(),
            "date" if meta.published_at.is_none() => meta.published_at = text(),
            "meta" => {
                let content = node.attribute("content").unwrap_or_default();
                match (node.attribute("name"), node.attribute("property")) {
                    (Some("calibre:series"), _) => meta.series = non_empty(content),
                    (Some("calibre:series_index"), _) => {
                        meta.series_index = content.trim().parse().ok()
                    }
                    (Some("cover"), _) => cover_id = non_empty(content),
                    (_, Some("belongs-to-collection")) => {
                        if let Some(name) = text() {
                            collection
                                .get_or_insert((node.attribute("id").map(str::to_owned), name));
                        }
                    }
                    (_, Some(prop)) => {
                        if let (Some(target), Some(value)) = (node.attribute("refines"), text()) {
                            refines
                                .entry(target.trim_start_matches('#').to_owned())
                                .or_default()
                                .push((prop.to_owned(), value));
                        }
                    }
                    _ => {}
                }
            }
            "item" => {
                if let (Some(id), Some(href)) = (node.attribute("id"), node.attribute("href")) {
                    manifest_order.push(id.to_owned());
                    manifest.insert(
                        id.to_owned(),
                        ManifestItem {
                            href: href.to_owned(),
                            media_type: node.attribute("media-type").unwrap_or_default().to_owned(),
                            properties: node.attribute("properties").unwrap_or_default().to_owned(),
                        },
                    );
                }
            }
            _ => {}
        }
    }

    // EPUB3 collections are used only when no calibre series is present.
    if meta.series.is_none()
        && let Some((id, name)) = collection
    {
        let props = id.and_then(|id| refines.remove(&id)).unwrap_or_default();
        let is_series = props
            .iter()
            .find(|(p, _)| p == "collection-type")
            .is_none_or(|(_, v)| v == "series");
        if is_series {
            meta.series = Some(name);
            meta.series_index = props
                .iter()
                .find(|(p, _)| p == "group-position")
                .and_then(|(_, v)| v.trim().parse().ok());
        }
    }

    let is_image =
        |item: &ManifestItem| item.media_type.starts_with("image/") || is_image_name(&item.href);
    let cover = manifest
        .values()
        .find(|i| i.properties.split_whitespace().any(|p| p == "cover-image"))
        .or_else(|| {
            cover_id
                .as_ref()
                .and_then(|id| manifest.get(id))
                .filter(|i| is_image(i))
        })
        .or_else(|| {
            manifest_order
                .iter()
                .filter_map(|id| manifest.get(id).map(|i| (id, i)))
                .find(|(id, i)| {
                    is_image(i)
                        && (id.to_lowercase().contains("cover")
                            || i.href.to_lowercase().contains("cover"))
                })
                .map(|(_, i)| i)
        })
        .or_else(|| {
            manifest_order
                .iter()
                .filter_map(|id| manifest.get(id))
                .find(|i| is_image(i))
        })
        .map(|i| resolve(opf_path, &i.href));

    Ok((meta, cover))
}

pub fn extract(path: &Path) -> Result<Extracted> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path)?)?;
    let container =
        String::from_utf8_lossy(&read_entry(&mut zip, "META-INF/container.xml")?).into_owned();
    let opf_path = rootfile(&container)?;
    let opf = String::from_utf8_lossy(&read_entry(&mut zip, &opf_path)?).into_owned();
    let (meta, cover_path) = parse_opf(&opf, &opf_path)?;
    let cover = cover_path.and_then(|p| read_entry(&mut zip, &p).ok());
    Ok(Extracted { meta, cover })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::testutil::{png, write_zip};

    const CONTAINER: &[u8] = br#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#;

    const OPF2: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:opf="http://www.idpf.org/2007/opf">
    <dc:title>The Fellowship of the Ring</dc:title>
    <dc:creator opf:role="aut">J. R. R. Tolkien</dc:creator>
    <dc:language>en</dc:language>
    <dc:publisher>Allen &amp; Unwin</dc:publisher>
    <dc:date>1954-07-29</dc:date>
    <dc:description>&lt;p&gt;First &lt;i&gt;volume&lt;/i&gt;&lt;/p&gt;</dc:description>
    <meta name="calibre:series" content="The Lord of the Rings"/>
    <meta name="calibre:series_index" content="1.0"/>
    <meta name="cover" content="cover-img"/>
  </metadata>
  <manifest>
    <item id="ch1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="cover-img" href="images/My%20Cover.png" media-type="image/png"/>
  </manifest>
</package>"#;

    #[test]
    fn opf2_with_calibre_series() {
        let (m, cover) = parse_opf(OPF2, "OEBPS/content.opf").unwrap();
        assert_eq!(m.title.as_deref(), Some("The Fellowship of the Ring"));
        assert_eq!(m.authors, ["J. R. R. Tolkien"]);
        assert_eq!(m.series.as_deref(), Some("The Lord of the Rings"));
        assert_eq!(m.series_index, Some(1.0));
        assert_eq!(m.language.as_deref(), Some("en"));
        assert_eq!(m.publisher.as_deref(), Some("Allen & Unwin"));
        assert_eq!(m.description.as_deref(), Some("First volume"));
        assert_eq!(cover.as_deref(), Some("OEBPS/images/My Cover.png"));
    }

    #[test]
    fn opf3_collection_and_cover_image_property() {
        let opf = r##"<package xmlns="http://www.idpf.org/2007/opf" version="3.0">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>Dune Messiah</dc:title>
    <dc:creator>Frank Herbert</dc:creator>
    <meta property="belongs-to-collection" id="c01">Dune</meta>
    <meta refines="#c01" property="collection-type">series</meta>
    <meta refines="#c01" property="group-position">2</meta>
  </metadata>
  <manifest>
    <item id="x" href="../img/c.jpg" media-type="image/jpeg" properties="cover-image"/>
  </manifest>
</package>"##;
        let (m, cover) = parse_opf(opf, "OPS/book.opf").unwrap();
        assert_eq!(m.series.as_deref(), Some("Dune"));
        assert_eq!(m.series_index, Some(2.0));
        assert_eq!(cover.as_deref(), Some("img/c.jpg"));
    }

    #[test]
    fn extract_from_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.epub");
        let cover = png([200, 10, 10]);
        write_zip(
            &path,
            &[
                ("mimetype", b"application/epub+zip"),
                ("META-INF/container.xml", CONTAINER),
                ("OEBPS/content.opf", OPF2.as_bytes()),
                ("OEBPS/images/My Cover.png", &cover),
            ],
        );
        let ex = extract(&path).unwrap();
        assert_eq!(ex.meta.title.as_deref(), Some("The Fellowship of the Ring"));
        assert_eq!(ex.cover, Some(cover));
    }

    #[test]
    fn broken_epub_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("broken.epub");
        std::fs::write(&path, b"not a zip").unwrap();
        assert!(extract(&path).is_err());
    }
}
