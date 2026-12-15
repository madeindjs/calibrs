//! Small, blurred previews of a book's pages, used as a decorative backdrop.
//! They are computed on demand and never stored.

use crate::metadata::is_image_name;
use crate::model::Format;
use crate::{Error, Result};
use image::imageops::FilterType;
use rayon::prelude::*;
use std::io::Read;
use std::path::Path;

/// Width of a preview, in pixels. Previews are drawn much larger, so the
/// upscaling adds to the blur.
const WIDTH: u32 = 400;
/// Gaussian blur radius applied to a preview.
const BLUR: f32 = 1.5;

/// A decoded, blurred page, ready to be drawn.
#[derive(Debug, Clone)]
pub struct PagePreview {
    pub width: u32,
    pub height: u32,
    /// RGBA8 pixels.
    pub rgba: Vec<u8>,
}

/// Up to `count` pages spread over the book from 10% of it, shrunk and
/// blurred.
pub fn previews(path: &Path, count: usize) -> Result<Vec<PagePreview>> {
    let pages = match Format::from_path(path) {
        Some(Format::Cbz | Format::Epub) => zip_pages(path, count)?,
        Some(Format::Cbr) => cbr_pages(path, count)?,
        Some(Format::Pdf) => pdf_pages(path, count)?,
        None => return Err(Error::Unsupported(path.to_owned())),
    };
    Ok(pages
        .par_iter()
        .filter_map(|bytes| preview(bytes).ok())
        .collect())
}

fn preview(bytes: &[u8]) -> Result<PagePreview> {
    let img = image::load_from_memory(bytes)?;
    let height = (WIDTH as f32 * img.height() as f32 / img.width().max(1) as f32).round() as u32;
    let img = img
        .resize_exact(WIDTH, height.clamp(1, WIDTH * 4), FilterType::Triangle)
        .fast_blur(BLUR)
        .to_rgba8();
    Ok(PagePreview {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
    })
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

/// Image entries of a zip in reading order (CBZ pages, EPUB illustrations).
fn zip_pages(path: &Path, count: usize) -> Result<Vec<Vec<u8>>> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path)?)?;
    let mut names: Vec<String> = zip
        .file_names()
        .filter_map(|n| n.ok())
        .filter(|n| is_image_name(n))
        .map(|n| n.into_owned())
        .collect();
    names.sort_by(|a, b| natord::compare_ignore_case(a, b));
    let mut out = Vec::new();
    for i in spread(names.len(), count) {
        let mut buf = Vec::new();
        if zip.by_name(&names[i])?.read_to_end(&mut buf).is_ok() {
            out.push(buf);
        }
    }
    Ok(out)
}

#[cfg(feature = "cbr")]
fn cbr_pages(path: &Path, count: usize) -> Result<Vec<Vec<u8>>> {
    use std::collections::HashMap;
    let invalid = |e: unrar::error::UnrarError| Error::Invalid {
        path: path.to_owned(),
        reason: e.to_string(),
    };
    let mut names = Vec::new();
    for entry in unrar::Archive::new(path)
        .open_for_listing()
        .map_err(invalid)?
    {
        let entry = entry.map_err(invalid)?;
        let name = entry.filename.to_string_lossy().replace('\\', "/");
        if entry.is_file() && is_image_name(&name) {
            names.push(name);
        }
    }
    names.sort_by(|a, b| natord::compare_ignore_case(a, b));
    let wanted: Vec<&str> = spread(names.len(), count)
        .into_iter()
        .map(|i| names[i].as_str())
        .collect();

    let mut found = HashMap::new();
    let mut archive = unrar::Archive::new(path)
        .open_for_processing()
        .map_err(invalid)?;
    while found.len() < wanted.len()
        && let Some(header) = archive.read_header().map_err(invalid)?
    {
        let name = header.entry().filename.to_string_lossy().replace('\\', "/");
        archive = if wanted.contains(&name.as_str()) {
            let (data, rest) = header.read().map_err(invalid)?;
            found.insert(name, data);
            rest
        } else {
            header.skip().map_err(invalid)?
        };
    }
    Ok(wanted.iter().filter_map(|n| found.remove(*n)).collect())
}

#[cfg(not(feature = "cbr"))]
fn cbr_pages(path: &Path, _: usize) -> Result<Vec<Vec<u8>>> {
    Err(Error::Unsupported(path.to_owned()))
}

/// Target height of a rendered PDF page: just enough for the preview.
const PDF_HEIGHT: f32 = 360.0;

fn pdf_pages(path: &Path, count: usize) -> Result<Vec<Vec<u8>>> {
    use hayro::hayro_interpret::InterpreterSettings;
    use hayro::hayro_syntax::Pdf;
    use hayro::vello_cpu::color::palette::css::WHITE;
    use hayro::{PixmapSettings, RenderCache, RenderSettings, render};

    let pdf = Pdf::new(std::fs::read(path)?).map_err(|e| Error::Invalid {
        path: path.to_owned(),
        reason: format!("{e:?}"),
    })?;
    let pages = pdf.pages();
    let cache = RenderCache::new();
    let mut out = Vec::new();
    for i in spread(pages.len(), count) {
        // Rendering may panic on exotic files.
        let png = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let page = &pages[i];
            let (_, h) = page.render_dimensions();
            let scale = if h > 0.0 {
                (PDF_HEIGHT / h).min(2.0)
            } else {
                1.0
            };
            render(
                page,
                &cache,
                &InterpreterSettings::default(),
                &RenderSettings::default(),
                &PixmapSettings {
                    x_scale: scale,
                    y_scale: scale,
                    bg_color: WHITE,
                },
            )
            .into_png()
            .ok()
        }));
        if let Ok(Some(png)) = png {
            out.push(png);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::testutil::{png, write_zip};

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
        let page = {
            let img = image::RgbImage::from_pixel(400, 600, image::Rgb([9, 9, 9]));
            let mut out = std::io::Cursor::new(Vec::new());
            img.write_to(&mut out, image::ImageFormat::Png).unwrap();
            out.into_inner()
        };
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
    fn pdf_previews() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.pdf");
        std::fs::write(&path, crate::metadata::pdf::tests::minimal_pdf()).unwrap();
        assert_eq!(previews(&path, 4).unwrap().len(), 1);
    }
}
