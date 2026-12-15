//! Built-in EPUB reader: foliate-js running in the system webview (`iced_wry`).
//!
//! The page and its scripts are embedded in the binary and served, with the book
//! itself, from a `calibrs://` custom protocol: nothing is extracted to disk.

use calibrs_core::model::{Book, Id};
use iced_wry::{WebViewConfig, WebViewController};
use include_dir::{Dir, include_dir};
use serde::Deserialize;
use std::borrow::Cow;
use std::path::PathBuf;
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
    pub controller: WebViewController,
    /// Share of the book read so far, once the page reported it.
    pub fraction: Option<f64>,
    /// Title of the current chapter, from the table of contents.
    pub chapter: Option<String>,
    /// Where the progress slider is being dragged.
    pub seeking: Option<f64>,
    pub error: Option<String>,
}

impl ReaderState {
    /// Prepare a webview for `book`, resuming at `last` (an EPUB CFI). It is created
    /// in the window by `controller.create_task`.
    pub fn new(book: &Book, last: Option<String>) -> Self {
        let path = book.path.clone();
        let init = format!(
            "window.CALIBRS = {};",
            serde_json::json!({ "lastLocation": last })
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
        ReaderState {
            book_id: book.id,
            controller: WebViewController::new(config),
            fraction: None,
            chapter: None,
            seeking: None,
            error: None,
        }
    }

    pub fn next(&self) {
        self.controller.evaluate_script("calibrs.next()");
    }

    pub fn prev(&self) {
        self.controller.evaluate_script("calibrs.prev()");
    }

    pub fn go_to_fraction(&self, fraction: f64) {
        let f = fraction.clamp(0.0, 1.0);
        self.controller
            .evaluate_script(&format!("calibrs.goToFraction({f})"));
    }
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
    fn only_web_links_leave_the_reader() {
        assert!(is_web_link("https://example.com"));
        assert!(is_web_link("mailto:a@b.c"));
        assert!(!is_web_link("file:///etc/passwd"));
        assert!(!is_web_link("javascript:alert(1)"));
    }
}
