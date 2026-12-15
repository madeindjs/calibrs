//! Pages of a book as images: small blurred previews used as a decorative backdrop,
//! and full pages for the built-in comic and PDF reader. They are computed on demand
//! and never stored.

use crate::metadata::is_image_name;
use crate::model::Format;
use crate::{Error, Result};
use image::imageops::FilterType;
use image::{DynamicImage, RgbaImage};
use rayon::prelude::*;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Width of a preview, in pixels. Previews are drawn much larger, so the
/// upscaling adds to the blur.
const WIDTH: u32 = 400;
/// Gaussian blur radius applied to a preview.
const BLUR: f32 = 1.5;
/// Target height of a PDF page rendered for a preview: just enough for it.
const PREVIEW_PDF_HEIGHT: f32 = 360.0;

/// A decoded page, ready to be drawn.
#[derive(Debug, Clone)]
pub struct PagePreview {
    pub width: u32,
    pub height: u32,
    /// RGBA8 pixels.
    pub rgba: Vec<u8>,
}

impl From<RgbaImage> for PagePreview {
    fn from(img: RgbaImage) -> Self {
        PagePreview {
            width: img.width(),
            height: img.height(),
            rgba: img.into_raw(),
        }
    }
}

/// Up to `count` pages spread over the book from 10% of it, shrunk and
/// blurred.
pub fn previews(path: &Path, count: usize) -> Result<Vec<PagePreview>> {
    let source = PageSource::open(path)?;
    let pages = source.read(&spread(source.len(), count), PREVIEW_PDF_HEIGHT)?;
    Ok(pages
        .par_iter()
        .filter_map(|(_, page)| preview(page).ok())
        .collect())
}

fn preview(page: &RawPage) -> Result<PagePreview> {
    let img = page.decode()?;
    let height = (WIDTH as f32 * img.height() as f32 / img.width().max(1) as f32).round() as u32;
    Ok(img
        .resize_exact(WIDTH, height.clamp(1, WIDTH * 4), FilterType::Triangle)
        .fast_blur(BLUR)
        .to_rgba8()
        .into())
}

/// Share of the book skipped at its start: cover, credits, contents.
const SKIP_PERCENT: usize = 10;

/// Indices of `count` items spread evenly over `len`, starting at 10% of it
/// (the first pages are rarely the content), but keeping at least one.
fn spread(len: usize, count: usize) -> Vec<usize> {
    let skip = (len * SKIP_PERCENT / 100).min(len.saturating_sub(1));
    let len = len - skip;
    let count = count.min(len);
    (0..count).map(|i| skip + i * len / count).collect()
}

/// A page as read from the file, before decoding.
enum RawPage {
    /// An image file (JPEG, PNG…) from an archive.
    Encoded(Vec<u8>),
    /// A rendered PDF page.
    Rgba(RgbaImage),
}

impl RawPage {
    fn decode(&self) -> Result<DynamicImage> {
        Ok(match self {
            RawPage::Encoded(bytes) => image::load_from_memory(bytes)?,
            RawPage::Rgba(img) => DynamicImage::ImageRgba8(img.clone()),
        })
    }

    fn into_image(self) -> Result<DynamicImage> {
        Ok(match self {
            RawPage::Encoded(bytes) => image::load_from_memory(&bytes)?,
            RawPage::Rgba(img) => DynamicImage::ImageRgba8(img),
        })
    }
}

/// The pages of a book, listed once so that each one can then be read quickly.
pub struct PageSource {
    path: PathBuf,
    kind: SourceKind,
}

impl std::fmt::Debug for PageSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PageSource")
            .field("path", &self.path)
            .field("pages", &self.len())
            .finish()
    }
}

enum SourceKind {
    /// Image entries of a zip in reading order (CBZ pages, EPUB illustrations).
    Zip(Vec<String>),
    /// Image entries of a RAR in reading order.
    Rar(Vec<String>),
    Pdf(hayro::hayro_syntax::Pdf),
}

impl PageSource {
    pub fn open(path: &Path) -> Result<Self> {
        let kind = match Format::from_path(path) {
            Some(Format::Cbz | Format::Epub) => SourceKind::Zip(zip_names(path)?),
            Some(Format::Cbr) => SourceKind::Rar(rar_names(path)?),
            Some(Format::Pdf) => {
                SourceKind::Pdf(hayro::hayro_syntax::Pdf::new(std::fs::read(path)?).map_err(
                    |e| Error::Invalid {
                        path: path.to_owned(),
                        reason: format!("{e:?}"),
                    },
                )?)
            }
            None => return Err(Error::Unsupported(path.to_owned())),
        };
        Ok(PageSource {
            path: path.to_owned(),
            kind,
        })
    }

    /// Number of pages.
    pub fn len(&self) -> usize {
        match &self.kind {
            SourceKind::Zip(names) | SourceKind::Rar(names) => names.len(),
            SourceKind::Pdf(pdf) => pdf.pages().len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Page `index`, decoded and shrunk to at most `max_height` pixels (PDF pages
    /// are rendered at that height).
    pub fn page(&self, index: usize, max_height: u32) -> Result<PagePreview> {
        let not_found = || Error::Invalid {
            path: self.path.clone(),
            reason: format!("cannot read page {}", index + 1),
        };
        let (_, raw) = self
            .read(&[index], max_height as f32)?
            .into_iter()
            .next()
            .ok_or_else(not_found)?;
        let img = raw.into_image()?;
        let img = if img.height() > max_height {
            let width = (img.width() as f64 * max_height as f64 / img.height() as f64).round();
            img.resize_exact((width as u32).max(1), max_height, FilterType::Triangle)
        } else {
            img
        };
        Ok(img.to_rgba8().into())
    }

    /// The pages at `indices` (which must be sorted), skipping the unreadable ones.
    fn read(&self, indices: &[usize], pdf_height: f32) -> Result<Vec<(usize, RawPage)>> {
        match &self.kind {
            SourceKind::Zip(names) => {
                let mut zip = zip::ZipArchive::new(std::fs::File::open(&self.path)?)?;
                let mut out = Vec::new();
                for &i in indices {
                    let Some(name) = names.get(i) else { continue };
                    let mut buf = Vec::new();
                    if zip.by_name(name)?.read_to_end(&mut buf).is_ok() {
                        out.push((i, RawPage::Encoded(buf)));
                    }
                }
                Ok(out)
            }
            SourceKind::Rar(names) => rar_read(&self.path, names, indices),
            SourceKind::Pdf(pdf) => Ok(pdf_read(pdf, indices, pdf_height)),
        }
    }
}

fn zip_names(path: &Path) -> Result<Vec<String>> {
    let zip = zip::ZipArchive::new(std::fs::File::open(path)?)?;
    let mut names: Vec<String> = zip
        .file_names()
        .filter_map(|n| n.ok())
        .filter(|n| is_image_name(n))
        .map(|n| n.into_owned())
        .collect();
    names.sort_by(|a, b| natord::compare_ignore_case(a, b));
    Ok(names)
}

#[cfg(feature = "cbr")]
fn rar_error(path: &Path) -> impl Fn(unrar::error::UnrarError) -> Error + '_ {
    move |e| Error::Invalid {
        path: path.to_owned(),
        reason: e.to_string(),
    }
}

#[cfg(feature = "cbr")]
fn rar_names(path: &Path) -> Result<Vec<String>> {
    let invalid = rar_error(path);
    let mut names = Vec::new();
    for entry in unrar::Archive::new(path)
        .open_for_listing()
        .map_err(&invalid)?
    {
        let entry = entry.map_err(&invalid)?;
        let name = entry.filename.to_string_lossy().replace('\\', "/");
        if entry.is_file() && is_image_name(&name) {
            names.push(name);
        }
    }
    names.sort_by(|a, b| natord::compare_ignore_case(a, b));
    Ok(names)
}

/// RAR entries can only be read in archive order: one pass picks all the pages wanted.
#[cfg(feature = "cbr")]
fn rar_read(path: &Path, names: &[String], indices: &[usize]) -> Result<Vec<(usize, RawPage)>> {
    use std::collections::HashMap;
    let invalid = rar_error(path);
    let wanted: HashMap<&str, usize> = indices
        .iter()
        .filter_map(|&i| names.get(i).map(|n| (n.as_str(), i)))
        .collect();
    let mut found = Vec::new();
    let mut archive = unrar::Archive::new(path)
        .open_for_processing()
        .map_err(&invalid)?;
    while found.len() < wanted.len()
        && let Some(header) = archive.read_header().map_err(&invalid)?
    {
        let name = header.entry().filename.to_string_lossy().replace('\\', "/");
        archive = match wanted.get(name.as_str()) {
            Some(&i) => {
                let (data, rest) = header.read().map_err(&invalid)?;
                found.push((i, RawPage::Encoded(data)));
                rest
            }
            None => header.skip().map_err(&invalid)?,
        };
    }
    found.sort_by_key(|(i, _)| *i);
    Ok(found)
}

#[cfg(not(feature = "cbr"))]
fn rar_names(path: &Path) -> Result<Vec<String>> {
    Err(Error::Unsupported(path.to_owned()))
}

#[cfg(not(feature = "cbr"))]
fn rar_read(path: &Path, _: &[String], _: &[usize]) -> Result<Vec<(usize, RawPage)>> {
    Err(Error::Unsupported(path.to_owned()))
}

fn pdf_read(
    pdf: &hayro::hayro_syntax::Pdf,
    indices: &[usize],
    height: f32,
) -> Vec<(usize, RawPage)> {
    use hayro::hayro_interpret::InterpreterSettings;
    use hayro::vello_cpu::color::palette::css::WHITE;
    use hayro::{PixmapSettings, RenderCache, RenderSettings, render};

    let pages = pdf.pages();
    let cache = RenderCache::new();
    let mut out = Vec::new();
    for &i in indices {
        let Some(page) = pages.get(i) else { continue };
        // Rendering may panic on exotic files.
        let rendered = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let (_, h) = page.render_dimensions();
            let scale = if h > 0.0 { (height / h).min(4.0) } else { 1.0 };
            let pixmap = render(
                page,
                &cache,
                &InterpreterSettings::default(),
                &RenderSettings::default(),
                &PixmapSettings {
                    x_scale: scale,
                    y_scale: scale,
                    bg_color: WHITE,
                },
            );
            // On an opaque white background, premultiplied and straight alpha agree.
            let (w, h) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
            RgbaImage::from_raw(w, h, pixmap.data_as_u8_slice().to_vec())
        }));
        if let Ok(Some(img)) = rendered {
            out.push((i, RawPage::Rgba(img)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::testutil::{png, write_zip};

    fn sized_png(w: u32, h: u32, v: u8) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(w, h, image::Rgb([v, v, v]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn spread_skips_first_pages_and_covers_the_book() {
        assert_eq!(spread(0, 4), Vec::<usize>::new());
        assert_eq!(spread(1, 4), [0]);
        assert_eq!(spread(3, 4), [0, 1, 2]);
        assert_eq!(spread(23, 4), [2, 7, 12, 17]);
        assert_eq!(spread(200, 4), [20, 65, 110, 155]);
    }

    #[test]
    fn cbz_previews_are_small_and_keep_ratio() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.cbz");
        let page = sized_png(400, 600, 9);
        let cover = png([1, 1, 1]);
        write_zip(
            &path,
            &[
                ("p1.png", &cover),
                ("p2.png", &page),
                ("p3.png", &page),
                ("notes.txt", b"hi"),
            ],
        );
        let p = previews(&path, 1).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!((p[0].width, p[0].height), (WIDTH, WIDTH * 3 / 2));
        assert_eq!(p[0].rgba.len(), (p[0].width * p[0].height * 4) as usize);
    }

    #[test]
    fn cbz_pages_in_natural_order_and_shrunk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.cbz");
        let (p2, p10, p1) = (
            sized_png(40, 60, 2),
            sized_png(40, 60, 10),
            sized_png(80, 120, 1),
        );
        write_zip(
            &path,
            &[
                ("p10.png", &p10),
                ("p2.png", &p2),
                ("p1.png", &p1),
                ("a.txt", b""),
            ],
        );
        let source = PageSource::open(&path).unwrap();
        assert_eq!(source.len(), 3);
        let first = source.page(0, 60).unwrap();
        assert_eq!((first.width, first.height), (40, 60), "shrunk to fit");
        assert_eq!(first.rgba[0], 1, "p1 comes first");
        assert_eq!(source.page(1, 1000).unwrap().rgba[0], 2);
        assert_eq!(source.page(2, 1000).unwrap().rgba[0], 10, "p10 comes last");
        assert!(source.page(3, 1000).is_err());
    }

    #[test]
    fn pdf_previews_and_pages() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.pdf");
        std::fs::write(&path, crate::metadata::pdf::tests::minimal_pdf()).unwrap();
        assert_eq!(previews(&path, 4).unwrap().len(), 1);
        let source = PageSource::open(&path).unwrap();
        assert_eq!(source.len(), 1);
        let page = source.page(0, 500).unwrap();
        assert!((499..=500).contains(&page.height), "{}", page.height);
        assert_eq!(&page.rgba[..4], &[255, 255, 255, 255], "white background");
    }
}
