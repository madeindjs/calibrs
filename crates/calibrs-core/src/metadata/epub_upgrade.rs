//! Upgrade an EPUB 2 package to EPUB 3 (what Calibre's "Upgrade book
//! internals" does): bump the package version, add `dcterms:modified`, turn
//! legacy `opf:*` attributes and calibre series metadata into EPUB 3
//! refinements, flag the cover image, and generate an XHTML navigation
//! document from the NCX (kept for older readers) and the legacy `<guide>`.
//!
//! Like [`super::epub_write`], the OPF is patched by byte ranges so that
//! everything we do not touch is preserved verbatim.

use super::epub::{self, read_entry, resolve, rootfile};
use super::epub_write::{escape, rewrite_archive};
use crate::{Error, Result};
use roxmltree::Node;
use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;

const OPF_NS: &str = "http://www.idpf.org/2007/opf";
const NAV_TYPE: &str = "application/xhtml+xml";
const NCX_TYPE: &str = "application/x-dtbncx+xml";

/// Result of upgrading an OPF document.
#[derive(Debug)]
pub(crate) struct Upgraded {
    pub opf: String,
    /// Zip path and content of the generated navigation document.
    pub nav: (String, String),
}

/// Upgrade the EPUB at `path` to EPUB 3 in place. Returns `false` when the
/// book already is EPUB 3 (the file is then left untouched).
pub fn upgrade_epub(path: &Path) -> Result<bool> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path)?)?;
    let container =
        String::from_utf8_lossy(&read_entry(&mut zip, "META-INF/container.xml")?).into_owned();
    let opf_path = rootfile(&container)?;
    let opf = String::from_utf8_lossy(&read_entry(&mut zip, &opf_path)?).into_owned();
    let title = epub::parse_opf(&opf, &opf_path)?.0.title;

    let ncx = match ncx_path(&opf, &opf_path)? {
        Some(p) => read_entry(&mut zip, &p)
            .ok()
            .map(|b| (p, String::from_utf8_lossy(&b).into_owned())),
        None => None,
    };
    let names: HashSet<String> = zip
        .file_names()
        .filter_map(|n| n.ok().map(|n| n.into_owned()))
        .collect();
    let ncx = ncx.as_ref().map(|(p, x)| (p.as_str(), x.as_str()));
    let Some(up) = upgrade_opf(&opf, &opf_path, ncx, &names, &utc_timestamp(now_secs()))? else {
        return Ok(false);
    };

    rewrite_archive(
        path,
        &mut zip,
        &opf_path,
        &up.opf,
        &[(up.nav.0, up.nav.1.into_bytes())],
        &[],
        |check| {
            if check.meta.title != title {
                return Err(Error::Invalid {
                    path: path.to_owned(),
                    reason: "metadata check failed after upgrade".into(),
                });
            }
            Ok(())
        },
    )
    .map(|()| true)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// `YYYY-MM-DDThh:mm:ssZ` for a unix timestamp.
fn utc_timestamp(secs: i64) -> String {
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children()
        .find(|n| n.is_element() && n.tag_name().name() == name)
}

/// Zip path of the NCX table of contents, if the package declares one.
fn ncx_path(opf: &str, opf_path: &str) -> Result<Option<String>> {
    let doc = roxmltree::Document::parse(opf)?;
    let items: Vec<Node> = doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "item")
        .collect();
    let toc_id = doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "spine")
        .and_then(|s| s.attribute("toc"));
    let item = items
        .iter()
        .find(|i| i.attribute("media-type") == Some(NCX_TYPE))
        .or_else(|| items.iter().find(|i| i.attribute("id") == toc_id))
        .and_then(|i| i.attribute("href"));
    Ok(item.map(|h| resolve(opf_path, h)))
}

/// The qualified tag name of `node` as written in `xml` (e.g. `dc:creator`).
fn qname<'x>(xml: &'x str, node: Node) -> &'x str {
    let start = node.range().start + 1;
    let len = xml[start..]
        .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .unwrap_or(0);
    &xml[start..start + len]
}

fn prefix_of(qname: &str) -> String {
    qname
        .split_once(':')
        .map_or(String::new(), |(p, _)| format!("{p}:"))
}

/// Range of an attribute including the whitespace that precedes it.
fn removal(xml: &str, attr: Range<usize>) -> Range<usize> {
    let bytes = xml.as_bytes();
    let mut start = attr.start;
    while start > 0 && bytes[start - 1].is_ascii_whitespace() {
        start -= 1;
    }
    start..attr.end
}

/// Position of the closing tag of `node`.
fn close_tag(xml: &str, node: Node) -> Result<usize> {
    let end = node.range().end;
    xml[..end]
        .rfind("</")
        .filter(|&p| p > node.range().start)
        .ok_or_else(|| Error::Xml(format!("<{}> is empty", node.tag_name().name())))
}

fn unique(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_owned();
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|c| !taken(c))
        .unwrap()
}

struct Entry {
    label: String,
    href: Option<String>,
    children: Vec<Entry>,
}

/// Normalize `dir/href` (no percent decoding) and express it relative to `from`.
fn rebase(dir: &str, from: &str, href: &str) -> String {
    let (path, fragment) = match href.split_once('#') {
        Some((p, f)) => (p, Some(f)),
        None => (href, None),
    };
    let mut target: Vec<&str> = Vec::new();
    for seg in dir.split('/').chain(path.split('/')) {
        match seg {
            "" | "." => {}
            ".." => {
                target.pop();
            }
            s => target.push(s),
        }
    }
    let base: Vec<&str> = from.split('/').filter(|s| !s.is_empty()).collect();
    let common = base
        .iter()
        .zip(&target)
        .take_while(|(a, b)| a == b)
        .count()
        .min(target.len().saturating_sub(1));
    let mut parts: Vec<&str> = vec![".."; base.len() - common];
    parts.extend(&target[common..]);
    let mut out = parts.join("/");
    if let Some(f) = fragment {
        out.push('#');
        out.push_str(f);
    }
    out
}

fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(d, _)| d)
}

fn ncx_entries(ncx_path: &str, ncx: &str, opf_dir: &str) -> Result<Vec<Entry>> {
    fn walk(parent: Node, ncx_dir: &str, opf_dir: &str) -> Vec<Entry> {
        parent
            .children()
            .filter(|n| n.is_element() && n.tag_name().name() == "navPoint")
            .map(|p| {
                let label = child(p, "navLabel")
                    .and_then(|l| child(l, "text"))
                    .and_then(|t| t.text())
                    .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
                    .unwrap_or_default();
                let href = child(p, "content")
                    .and_then(|c| c.attribute("src"))
                    .map(|s| rebase(ncx_dir, opf_dir, s));
                Entry {
                    label,
                    href,
                    children: walk(p, ncx_dir, opf_dir),
                }
            })
            .collect()
    }
    let doc = roxmltree::Document::parse(ncx)?;
    let map = doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "navMap")
        .ok_or_else(|| Error::Xml("NCX without navMap".into()))?;
    Ok(walk(map, dir_of(ncx_path), opf_dir))
}

fn render_entries(entries: &[Entry], depth: usize, out: &mut String) {
    let pad = "  ".repeat(depth);
    out.push_str(&format!("{pad}<ol>\n"));
    for e in entries {
        let label = if e.label.is_empty() {
            e.href.as_deref().unwrap_or("-")
        } else {
            &e.label
        };
        match &e.href {
            Some(h) => out.push_str(&format!(
                "{pad}  <li><a href=\"{}\">{}</a>",
                escape(h),
                escape(label)
            )),
            None => out.push_str(&format!("{pad}  <li><span>{}</span>", escape(label))),
        }
        if e.children.is_empty() {
            out.push_str("</li>\n");
        } else {
            out.push('\n');
            render_entries(&e.children, depth + 2, out);
            out.push_str(&format!("{pad}  </li>\n"));
        }
    }
    out.push_str(&format!("{pad}</ol>\n"));
}

fn landmark_type(guide_type: &str) -> Option<&'static str> {
    Some(match guide_type {
        "cover" => "cover",
        "title-page" => "titlepage",
        "toc" => "toc",
        "text" => "bodymatter",
        "index" => "index",
        "glossary" => "glossary",
        "bibliography" => "bibliography",
        "acknowledgements" => "acknowledgements",
        "dedication" => "dedication",
        "epigraph" => "epigraph",
        "foreword" => "foreword",
        "preface" => "preface",
        "copyright-page" => "copyright-page",
        _ => return None,
    })
}

/// Upgrade an OPF document. Returns `None` when it already is EPUB 3.
///
/// `ncx` is the zip path and content of the NCX, `names` every entry name of
/// the archive (to pick a free file name for the navigation document).
pub(crate) fn upgrade_opf(
    xml: &str,
    opf_path: &str,
    ncx: Option<(&str, &str)>,
    names: &HashSet<String>,
    now: &str,
) -> Result<Option<Upgraded>> {
    let doc = roxmltree::Document::parse(xml)?;
    let package = doc.root_element();
    let version = package
        .attribute_node("version")
        .ok_or_else(|| Error::Xml("package without version".into()))?;
    if version.value().trim().starts_with('3') {
        return Ok(None);
    }
    let metadata =
        child(package, "metadata").ok_or_else(|| Error::Xml("OPF without metadata".into()))?;
    let manifest =
        child(package, "manifest").ok_or_else(|| Error::Xml("OPF without manifest".into()))?;
    let spine = child(package, "spine");
    let guide = child(package, "guide");
    let meta_pfx = prefix_of(qname(xml, metadata));
    let item_pfx = prefix_of(qname(xml, manifest));
    let opf_dir = dir_of(opf_path);

    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut meta_add = String::new();
    edits.push((version.range_value(), "3.0".into()));

    let elements: Vec<Node> = metadata.children().filter(|n| n.is_element()).collect();
    let meta_with = |name: &str, value: &str| {
        elements.iter().find(|n| {
            n.tag_name().name() == "meta" && n.attribute(name).is_some_and(|v| v == value)
        })
    };
    let ids: HashSet<&str> = doc
        .descendants()
        .filter_map(|n| n.attribute("id"))
        .collect();

    if meta_with("property", "dcterms:modified").is_none() {
        meta_add.push_str(&format!(
            "\n    <{meta_pfx}meta property=\"dcterms:modified\">{now}</{meta_pfx}meta>"
        ));
    }

    // calibre series -> belongs-to-collection (the calibre metas are kept).
    let calibre = |name: &str| {
        meta_with("name", name)
            .and_then(|m| m.attribute("content"))
            .map(str::trim)
            .filter(|c| !c.is_empty())
    };
    if let Some(series) = calibre("calibre:series")
        && !elements
            .iter()
            .any(|n| n.attribute("property") == Some("belongs-to-collection"))
    {
        let id = unique("calibrs-series", |c| ids.contains(c));
        meta_add.push_str(&format!(
            "\n    <{meta_pfx}meta property=\"belongs-to-collection\" id=\"{id}\">{}</{meta_pfx}meta>\
             \n    <{meta_pfx}meta refines=\"#{id}\" property=\"collection-type\">series</{meta_pfx}meta>",
            escape(series)
        ));
        if let Some(index) = calibre("calibre:series_index") {
            meta_add.push_str(&format!(
                "\n    <{meta_pfx}meta refines=\"#{id}\" property=\"group-position\">{}</{meta_pfx}meta>",
                escape(index)
            ));
        }
    }

    // Legacy opf:* attributes on dc elements become refinements.
    let mut generated = 0;
    for el in &elements {
        let legacy: Vec<_> = el
            .attributes()
            .filter(|a| a.namespace() == Some(OPF_NS))
            .collect();
        if legacy.is_empty() {
            continue;
        }
        let name = el.tag_name().name();
        let mut refinements = Vec::new();
        for a in &legacy {
            let property = match (name, a.name()) {
                ("creator" | "contributor", "role") => Some("role"),
                ("creator" | "contributor", "file-as") => Some("file-as"),
                ("identifier", "scheme") => Some("identifier-type"),
                _ => None,
            };
            if let Some(p) = property
                && !a.value().trim().is_empty()
            {
                refinements.push((p, a.value().trim()));
            }
            edits.push((removal(xml, a.range()), String::new()));
        }
        if refinements.is_empty() {
            continue;
        }
        let id = match el.attribute("id") {
            Some(id) => id.to_owned(),
            None => {
                let id = unique(&format!("calibrs-{name}-{generated}"), |c| ids.contains(c));
                generated += 1;
                let at = el.range().start + 1 + qname(xml, *el).len();
                edits.push((at..at, format!(" id=\"{id}\"")));
                id
            }
        };
        for (property, value) in refinements {
            let scheme = if property == "role" {
                " scheme=\"marc:relators\""
            } else {
                ""
            };
            meta_add.push_str(&format!(
                "\n    <{meta_pfx}meta refines=\"#{id}\" property=\"{property}\"{scheme}>{}</{meta_pfx}meta>",
                escape(value)
            ));
        }
    }
    if !meta_add.is_empty() {
        let close = close_tag(xml, metadata)?;
        edits.push((close..close, format!("{meta_add}\n  ")));
    }

    // Manifest: cover flag and navigation document.
    let items: Vec<Node> = manifest
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "item")
        .collect();
    let has_prop = |n: &Node, p: &str| {
        n.attribute("properties")
            .is_some_and(|v| v.split_whitespace().any(|x| x == p))
    };
    if !items.iter().any(|i| has_prop(i, "cover-image"))
        && let Some(cover) = calibre_cover(&elements)
            .and_then(|id| items.iter().find(|i| i.attribute("id") == Some(id)))
        && cover
            .attribute("media-type")
            .is_some_and(|t| t.starts_with("image/"))
    {
        match cover.attribute_node("properties") {
            Some(p) => {
                let r = p.range_value();
                edits.push((r.end..r.end, " cover-image".into()));
            }
            None => {
                let at = cover.range().start + 1 + qname(xml, *cover).len();
                edits.push((at..at, " properties=\"cover-image\"".into()));
            }
        }
    }

    let nav_name = format!(
        "{}.xhtml",
        unique("nav", |stem| {
            let n = format!("{stem}.xhtml");
            names.contains(&join(opf_dir, &n))
                || items
                    .iter()
                    .any(|i| i.attribute("href") == Some(n.as_str()))
        })
    );
    let nav_id = unique("calibrs-nav", |c| ids.contains(c));
    let close = close_tag(xml, manifest)?;
    edits.push((
        close..close,
        format!(
            "  <{item_pfx}item id=\"{nav_id}\" href=\"{nav_name}\" media-type=\"{NAV_TYPE}\" properties=\"nav\"/>\n  "
        ),
    ));

    // Navigation document: NCX when present, else the spine.
    let entries = match ncx {
        Some((p, x)) => ncx_entries(p, x, opf_dir)?,
        None => Vec::new(),
    };
    let entries = if entries.is_empty() {
        spine
            .into_iter()
            .flat_map(|s| s.children().filter(|n| n.is_element()))
            .filter_map(|r| r.attribute("idref"))
            .filter_map(|id| items.iter().find(|i| i.attribute("id") == Some(id)))
            .filter_map(|i| i.attribute("href"))
            .enumerate()
            .map(|(n, href)| Entry {
                label: format!("Section {}", n + 1),
                href: Some(href.to_owned()),
                children: Vec::new(),
            })
            .collect()
    } else {
        entries
    };
    if entries.is_empty() {
        return Err(Error::Xml("no table of contents and an empty spine".into()));
    }

    let mut landmarks = Vec::new();
    if let Some(g) = guide {
        for r in g.children().filter(|n| n.is_element()) {
            if let (Some(t), Some(href)) = (
                r.attribute("type")
                    .and_then(|t| landmark_type(&t.to_ascii_lowercase())),
                r.attribute("href"),
            ) {
                let label = r.attribute("title").unwrap_or(t);
                landmarks.push((t, href.to_owned(), label.to_owned()));
            }
        }
        edits.push((removal(xml, g.range()), String::new()));
    }

    let lang = elements
        .iter()
        .find(|n| n.tag_name().name() == "language")
        .and_then(|n| n.text())
        .map(str::trim)
        .filter(|l| !l.is_empty());
    let lang_attrs = lang
        .map(|l| format!(" lang=\"{0}\" xml:lang=\"{0}\"", escape(l)))
        .unwrap_or_default();
    let mut nav = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n\
         <html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\"{lang_attrs}>\n\
         <head>\n  <meta charset=\"utf-8\"/>\n  <title>Table of Contents</title>\n</head>\n<body>\n\
         <nav epub:type=\"toc\" id=\"toc\">\n  <h1>Table of Contents</h1>\n"
    );
    render_entries(&entries, 1, &mut nav);
    nav.push_str("</nav>\n");
    if !landmarks.is_empty() {
        nav.push_str("<nav epub:type=\"landmarks\" id=\"landmarks\" hidden=\"hidden\">\n  <h2>Guide</h2>\n  <ol>\n");
        for (t, href, label) in &landmarks {
            nav.push_str(&format!(
                "    <li><a epub:type=\"{t}\" href=\"{}\">{}</a></li>\n",
                escape(href),
                escape(label)
            ));
        }
        nav.push_str("  </ol>\n</nav>\n");
    }
    nav.push_str("</body>\n</html>\n");
    roxmltree::Document::parse_with_options(
        &nav,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )?;

    edits.sort_by_key(|(r, _)| (std::cmp::Reverse(r.start), std::cmp::Reverse(r.end)));
    let mut opf = xml.to_owned();
    for (range, text) in edits {
        opf.replace_range(range, &text);
    }
    roxmltree::Document::parse(&opf)?;
    Ok(Some(Upgraded {
        opf,
        nav: (join(opf_dir, &nav_name), nav),
    }))
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

fn calibre_cover<'a>(elements: &[Node<'a, '_>]) -> Option<&'a str> {
    elements
        .iter()
        .find(|n| n.tag_name().name() == "meta" && n.attribute("name") == Some("cover"))
        .and_then(|n| n.attribute("content"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::testutil::write_zip;

    const CONTAINER: &[u8] = br#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#;

    const OPF2: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="bid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:opf="http://www.idpf.org/2007/opf">
    <dc:title>Dune</dc:title>
    <dc:creator opf:role="aut" opf:file-as="Herbert, Frank">Frank Herbert</dc:creator>
    <dc:identifier id="bid" opf:scheme="ISBN">9780441172719</dc:identifier>
    <dc:language>en</dc:language>
    <meta name="calibre:series" content="Dune"/>
    <meta name="calibre:series_index" content="1.0"/>
    <meta name="cover" content="cov"/>
  </metadata>
  <manifest>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
    <item id="cov" href="cover.jpg" media-type="image/jpeg"/>
    <item id="c1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="text/ch2.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine toc="ncx"><itemref idref="c1"/><itemref idref="c2"/></spine>
  <guide><reference type="cover" title="Cover" href="text/ch1.xhtml"/></guide>
</package>"#;

    const NCX: &str = r#"<?xml version="1.0"?>
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
  <navMap>
    <navPoint id="n1"><navLabel><text>Book One &amp; Co</text></navLabel><content src="text/ch1.xhtml"/>
      <navPoint id="n2"><navLabel><text>Part 1</text></navLabel><content src="text/ch1.xhtml#p1"/></navPoint>
    </navPoint>
    <navPoint id="n3"><navLabel><text>Book Two</text></navLabel><content src="text/ch2.xhtml"/></navPoint>
  </navMap>
</ncx>"#;

    fn upgrade(opf: &str, ncx: Option<&str>) -> Upgraded {
        upgrade_opf(
            opf,
            "OEBPS/content.opf",
            ncx.map(|x| ("OEBPS/toc.ncx", x)),
            &HashSet::new(),
            "2024-01-02T03:04:05Z",
        )
        .unwrap()
        .unwrap()
    }

    #[test]
    fn timestamp_formatting() {
        assert_eq!(utc_timestamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc_timestamp(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(utc_timestamp(1_709_164_800), "2024-02-29T00:00:00Z");
    }

    #[test]
    fn rebase_paths() {
        assert_eq!(rebase("OEBPS", "OEBPS", "text/a.xhtml#x"), "text/a.xhtml#x");
        assert_eq!(rebase("OEBPS/toc", "OEBPS", "../a.xhtml"), "a.xhtml");
        assert_eq!(rebase("", "OEBPS", "a.xhtml"), "../a.xhtml");
        assert_eq!(rebase("", "", "a.xhtml"), "a.xhtml");
    }

    #[test]
    fn opf_is_converted() {
        let up = upgrade(OPF2, Some(NCX));
        let opf = &up.opf;
        assert!(opf.contains("version=\"3.0\""));
        assert!(opf.contains("<meta property=\"dcterms:modified\">2024-01-02T03:04:05Z</meta>"));
        assert!(!opf.contains("opf:role") && !opf.contains("opf:scheme"));
        assert!(!opf.contains("<guide"));
        assert!(opf.contains("property=\"role\" scheme=\"marc:relators\">aut<"));
        assert!(opf.contains("property=\"file-as\">Herbert, Frank<"));
        assert!(opf.contains("property=\"identifier-type\">ISBN<"));
        assert!(opf.contains("id=\"calibrs-series\">Dune</meta>"));
        assert!(opf.contains("property=\"group-position\">1.0<"));
        assert!(opf.contains("properties=\"cover-image\""));
        assert!(opf.contains(
            "href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\""
        ));
        assert_eq!(up.nav.0, "OEBPS/nav.xhtml");

        // Still parses, with the same metadata.
        let (meta, _) = epub::parse_opf(opf, "OEBPS/content.opf").unwrap();
        assert_eq!(meta.title.as_deref(), Some("Dune"));
        assert_eq!(meta.authors, ["Frank Herbert"]);
        assert_eq!(meta.series.as_deref(), Some("Dune"));
    }

    #[test]
    fn nav_comes_from_the_ncx() {
        let nav = upgrade(OPF2, Some(NCX)).nav.1;
        assert!(nav.contains("<a href=\"text/ch1.xhtml\">Book One &amp; Co</a>"));
        assert!(nav.contains("<a href=\"text/ch1.xhtml#p1\">Part 1</a>"));
        assert!(nav.contains("<a href=\"text/ch2.xhtml\">Book Two</a>"));
        assert!(nav.contains("lang=\"en\""));
        assert!(nav.contains("epub:type=\"cover\" href=\"text/ch1.xhtml\">Cover"));
    }

    #[test]
    fn nav_falls_back_to_the_spine() {
        let nav = upgrade(OPF2, None).nav.1;
        assert!(nav.contains("<a href=\"text/ch1.xhtml\">Section 1</a>"));
        assert!(nav.contains("<a href=\"text/ch2.xhtml\">Section 2</a>"));
    }

    #[test]
    fn nav_name_avoids_collisions() {
        let names = HashSet::from(["OEBPS/nav.xhtml".to_owned()]);
        let up = upgrade_opf(OPF2, "OEBPS/content.opf", None, &names, "x")
            .unwrap()
            .unwrap();
        assert_eq!(up.nav.0, "OEBPS/nav-2.xhtml");
    }

    #[test]
    fn epub3_is_left_alone() {
        let opf = OPF2.replace("version=\"2.0\"", "version=\"3.0\"");
        assert!(
            upgrade_opf(&opf, "OEBPS/content.opf", None, &HashSet::new(), "x")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn epub_file_is_upgraded_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.epub");
        write_zip(
            &path,
            &[
                ("mimetype", b"application/epub+zip"),
                ("META-INF/container.xml", CONTAINER),
                ("OEBPS/content.opf", OPF2.as_bytes()),
                ("OEBPS/toc.ncx", NCX.as_bytes()),
                ("OEBPS/text/ch1.xhtml", b"<html>one</html>"),
            ],
        );
        assert!(upgrade_epub(&path).unwrap());
        assert!(!upgrade_epub(&path).unwrap(), "second run is a no-op");

        let mut zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        assert_eq!(zip.by_index(0).unwrap().name().unwrap(), "mimetype");
        assert!(read_entry(&mut zip, "OEBPS/nav.xhtml").is_ok());
        assert!(read_entry(&mut zip, "OEBPS/toc.ncx").is_ok(), "NCX is kept");
        assert_eq!(
            read_entry(&mut zip, "OEBPS/text/ch1.xhtml").unwrap(),
            b"<html>one</html>"
        );
        assert_eq!(
            epub::extract(&path).unwrap().meta.title.as_deref(),
            Some("Dune")
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
