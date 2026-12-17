//! Built-in reader. EPUBs: foliate-js running in the system webview (`iced_wry`);
//! the page and its scripts are embedded in the binary and served, with the book
//! itself, from a `calibrs://` custom protocol, so nothing is extracted to disk.
//! Comics and PDFs: their pages, decoded in the background and drawn by iced.

use calibrs_core::model::{Book, Id};
use calibrs_core::pages::PageSource;
use iced::widget::image;
use iced_wry::{WebViewConfig, WebViewController};
use include_dir::{Dir, include_dir};
use serde::Deserialize;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use wry::http::{Request, Response, StatusCode, header};
use wry::{NewWindowResponse, WebViewBuilder};

static ASSETS: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/assets/reader");

const SCHEME: &str = "calibrs";
/// Path the book is served at, relative to the page.
const BOOK_PATH: &str = "book.epub";

/// Origin of the reader page: wry maps custom schemes differently per platform.
fn base_url() -> &'static str {
    if cfg!(windows) {
        "http://calibrs.localhost/"
    } else {
        "calibrs://localhost/"
    }
}

/// A message posted by the page (`window.ipc.postMessage`).
#[derive(Debug, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ReaderEvent {
    /// The book is open and shown at its last position.
    Ready,
    /// The visible page changed.
    Relocate {
        cfi: Option<String>,
        fraction: f64,
        chapter: Option<String>,
    },
    /// The user pressed Escape inside the book.
    Close,
    /// A link to outside the book was clicked.
    Link {
        href: String,
    },
    Error {
        message: String,
    },
}

impl ReaderEvent {
    pub fn parse(body: &str) -> Option<Self> {
        serde_json::from_str(body)
            .inspect_err(|e| tracing::warn!("unexpected reader message {body:?}: {e}"))
            .ok()
    }
}

/// The book open in the built-in reader.
pub struct ReaderState {
    pub book_id: Id,
    pub view: ReaderView,
    /// Share of the book read so far, once known.
    pub fraction: Option<f64>,
    /// Where the reader is: the chapter title (EPUB) or "Page 3 / 120".
    pub label: Option<String>,
    /// Where the progress slider is being dragged.
    pub seeking: Option<f64>,
    pub error: Option<String>,
}

pub enum ReaderView {
    /// EPUB: foliate-js in a webview.
    Web(WebViewController),
    /// Comics and PDFs: one page image at a time, drawn by iced.
    Pages(PageViewer),
}

/// Pages kept decoded on each side of the current one.
const KEEP: usize = 2;

/// State of the comic / PDF viewer.
#[derive(Default)]
pub struct PageViewer {
    /// The book's pages, listed in the background when it opens.
    pub source: Option<Arc<PageSource>>,
    pub count: usize,
    pub current: usize,
    /// Manga: the next page is on the left.
    pub rtl: bool,
    pub pages: HashMap<usize, image::Handle>,
    loading: HashSet<usize>,
}

impl PageViewer {
    /// Show the opened book at `page` (clamped to its pages).
    pub fn opened(&mut self, source: Arc<PageSource>, page: usize) {
        self.count = source.len();
        self.current = page.min(self.count.saturating_sub(1));
        self.source = Some(source);
    }

    /// Pages to decode now: the current one first, then its neighbours. They are
    /// marked as loading.
    pub fn wanted(&mut self) -> Vec<usize> {
        if self.source.is_none() {
            return Vec::new();
        }
        let c = self.current;
        let around = [
            Some(c),
            c.checked_add(1),
            c.checked_sub(1),
            c.checked_add(2),
        ];
        let wanted: Vec<usize> = around
            .into_iter()
            .flatten()
            .filter(|i| *i < self.count)
            .filter(|i| !self.pages.contains_key(i) && !self.loading.contains(i))
            .collect();
        self.loading.extend(&wanted);
        wanted
    }

    pub fn loaded(&mut self, index: usize, page: Option<image::Handle>) {
        self.loading.remove(&index);
        if let Some(page) = page
            && index.abs_diff(self.current) <= KEEP
        {
            self.pages.insert(index, page);
        }
    }

    /// Go to `page`; whether it changed. Far pages are dropped from memory.
    pub fn go_to(&mut self, page: usize) -> bool {
        let page = page.min(self.count.saturating_sub(1));
        if page == self.current || self.count == 0 {
            return false;
        }
        self.current = page;
        self.pages.retain(|i, _| i.abs_diff(page) <= KEEP);
        true
    }

    /// Share of the book read once the current page is.
    pub fn fraction(&self) -> f64 {
        if self.count == 0 {
            0.0
        } else {
            (self.current + 1) as f64 / self.count as f64
        }
    }

    pub fn label(&self) -> String {
        format!("Page {} / {}", self.current + 1, self.count)
    }
}

impl ReaderState {
    /// Prepare a webview for an EPUB, resuming at `last`: an EPUB CFI or a chapter
    /// file, and the share read, used when the location cannot be found. It is
    /// created in the window by `controller.create_task`.
    pub fn web(book: &Book, last: Option<(String, f64)>) -> Self {
        let path = book.path.clone();
        let (location, fraction) = last.unzip();
        let init = format!(
            "window.CALIBRS = {};",
            serde_json::json!({ "lastLocation": location, "lastFraction": fraction })
        );
        let config = WebViewConfig::default()
            .url(format!("{}index.html", base_url()))
            .devtools(cfg!(debug_assertions))
            .initialization_script(init)
            .customize(move |builder| {
                let b = std::mem::replace(builder, WebViewBuilder::new());
                *builder = b
                    .with_custom_protocol(SCHEME.into(), move |_, request| serve(&path, &request))
                    // Stay on the reader page: links are handled by the page itself.
                    .with_navigation_handler(|url| {
                        url.starts_with(base_url())
                            || url.starts_with("blob:")
                            || url.starts_with("about:")
                            || url.starts_with("data:")
                    })
                    .with_new_window_req_handler(|_, _| NewWindowResponse::Deny);
            });
        Self::with_view(book.id, ReaderView::Web(WebViewController::new(config)))
    }

    /// A page viewer for a comic or PDF; its pages are listed by `PageSource::open`.
    pub fn pages(book: &Book, rtl: bool) -> Self {
        Self::with_view(
            book.id,
            ReaderView::Pages(PageViewer {
                rtl,
                ..Default::default()
            }),
        )
    }

    fn with_view(book_id: Id, view: ReaderView) -> Self {
        ReaderState {
            book_id,
            view,
            fraction: None,
            label: None,
            seeking: None,
            error: None,
        }
    }

    pub fn controller(&self) -> Option<&WebViewController> {
        match &self.view {
            ReaderView::Web(c) => Some(c),
            ReaderView::Pages(_) => None,
        }
    }
}

/// Turn the page of the webview: `right` follows the screen, foliate handles RTL books.
pub fn web_turn(controller: &WebViewController, right: bool) {
    controller.evaluate_script(if right {
        "calibrs.next()"
    } else {
        "calibrs.prev()"
    });
}

pub fn web_go_to_fraction(controller: &WebViewController, fraction: f64) {
    let f = fraction.clamp(0.0, 1.0);
    controller.evaluate_script(&format!("calibrs.goToFraction({f})"));
}

/// Answer a request of the page: the embedded assets, or the book itself.
fn serve(book: &PathBuf, request: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let path = request.uri().path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    let found = if path == BOOK_PATH {
        std::fs::read(book)
            .inspect_err(|e| tracing::error!("cannot read {}: {e}", book.display()))
            .ok()
            .map(|bytes| (Cow::Owned(bytes), "application/epub+zip"))
    } else {
        ASSETS
            .get_file(path)
            .map(|f| (Cow::Borrowed(f.contents()), mime(path)))
    };
    let response = match found {
        Some((body, mime)) => Response::builder()
            .header(header::CONTENT_TYPE, mime)
            .header(header::CACHE_CONTROL, "no-store")
            .body(body),
        None => Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Cow::Borrowed(&b""[..])),
    };
    response.unwrap_or_else(|e| {
        tracing::error!("reader response: {e}");
        Response::new(Cow::Borrowed(&b""[..]))
    })
}

/// WebKit refuses module scripts without a JavaScript MIME type.
fn mime(path: &str) -> &'static str {
    match path.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Links worth handing to the system (never `file:` or `javascript:`).
pub fn is_web_link(href: &str) -> bool {
    let lower = href.trim().to_ascii_lowercase();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|p| lower.starts_with(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(path: &str, book: &std::path::Path) -> Response<Cow<'static, [u8]>> {
        let request = Request::builder()
            .uri(format!("{}{path}", base_url()))
            .body(Vec::new())
            .unwrap();
        serve(&book.to_path_buf(), &request)
    }

    #[test]
    fn serves_page_scripts_and_book() {
        let dir = tempfile::tempdir().unwrap();
        let book = dir.path().join("b.epub");
        std::fs::write(&book, b"PK\x03\x04").unwrap();

        let page = get("", &book);
        assert_eq!(page.status(), StatusCode::OK);
        assert!(
            page.headers()[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with("text/html")
        );

        let js = get("foliate-js/view.js", &book);
        assert_eq!(js.status(), StatusCode::OK);
        assert!(
            js.headers()[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with("text/javascript")
        );
        assert!(get("index.js", &book).status() == StatusCode::OK);
        assert!(get("foliate-js/vendor/zip.js", &book).status() == StatusCode::OK);

        assert_eq!(get("book.epub", &book).body().as_ref(), b"PK\x03\x04");
        assert_eq!(get("nope.js", &book).status(), StatusCode::NOT_FOUND);
        assert_eq!(get("../Cargo.toml", &book).status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn parses_page_messages() {
        assert_eq!(
            ReaderEvent::parse(r#"{"type":"ready"}"#),
            Some(ReaderEvent::Ready)
        );
        assert_eq!(
            ReaderEvent::parse(
                r#"{"type":"relocate","cfi":"epubcfi(/6/4!/2)","fraction":0.25,"chapter":"One"}"#
            ),
            Some(ReaderEvent::Relocate {
                cfi: Some("epubcfi(/6/4!/2)".into()),
                fraction: 0.25,
                chapter: Some("One".into()),
            })
        );
        assert_eq!(ReaderEvent::parse("ping"), None);
    }

    #[test]
    fn page_viewer_loads_around_the_current_page_and_forgets_far_ones() {
        let mut v = PageViewer {
            count: 10,
            ..Default::default()
        };
        assert!(v.wanted().is_empty(), "nothing before the book is listed");
        // Pretend the book is open: an empty zip is enough for the bookkeeping.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.cbz");
        let mut empty_zip = b"PK\x05\x06".to_vec();
        empty_zip.resize(22, 0);
        std::fs::write(&path, empty_zip).unwrap();
        v.source = Some(Arc::new(PageSource::open(&path).unwrap()));
        v.current = 0;
        assert_eq!(v.wanted(), [0, 1, 2]);
        assert!(v.wanted().is_empty(), "already loading");
        let handle = || Some(image::Handle::from_rgba(1, 1, vec![0; 4]));
        for i in 0..3 {
            v.loaded(i, handle());
        }
        assert!(v.go_to(5));
        assert!(v.pages.is_empty(), "pages 0-2 are too far from 5");
        assert_eq!(v.wanted(), [5, 6, 4, 7]);
        assert!(!v.go_to(5));
        assert!(v.go_to(42));
        assert_eq!(v.current, 9, "clamped to the last page");
        assert_eq!(v.fraction(), 1.0);
        assert_eq!(v.label(), "Page 10 / 10");
    }

    #[test]
    fn only_web_links_leave_the_reader() {
        assert!(is_web_link("https://example.com"));
        assert!(is_web_link("mailto:a@b.c"));
        assert!(!is_web_link("file:///etc/passwd"));
        assert!(!is_web_link("javascript:alert(1)"));
    }
}
