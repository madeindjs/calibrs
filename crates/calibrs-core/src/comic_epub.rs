//! Colour comics for colour e-readers: the pages of a CBZ/CBR are cropped,
//! split and fitted into the screen like `comically` does for grayscale, but
//! keep their colours, then packaged as a fixed-layout EPUB in memory.

use crate::metadata::epub_write::escape;
use crate::{Error, Result};
use fast_image_resize as fir;
use image::{RgbImage, imageops};
use rayon::prelude::*;
use std::io::Write;
use std::path::Path;
use zip::write::SimpleFileOptions;

/// x, y, width, height of a region of a page.
type Rect = (u32, u32, u32, u32);

/// A page ready to be packaged.
struct Page {
    jpeg: Vec<u8>,
    width: u32,
    height: u32,
}

const JPEG_QUALITY: u8 = 85;
/// Luma above which a pixel counts as the white margin.
const WHITE_THRESHOLD: u8 = 230;
/// Margins thinner than this are kept.
const MIN_MARGIN: u32 = 10;
/// Kept around the content so the crop never cuts into it.
const SAFETY_MARGIN: u32 = 2;

/// Fixed-layout EPUB of the colour pages of `book`, fitted into `size`
/// (portrait width, height). `right_to_left` is for manga.
pub(crate) fn color_epub(book: &Path, size: (u32, u32), right_to_left: bool) -> Result<Vec<u8>> {
    let invalid = |reason: String| Error::Invalid {
        path: book.to_owned(),
        reason,
    };
    let archive = comically_core::comic_archive::unarchive_comic_iter(book)
        .map_err(|e| invalid(e.to_string()))?;
    // A page that cannot be read is skipped so one bad page keeps the volume.
    let mut files: Vec<_> = archive.flatten().collect();
    files.sort_by(|a, b| {
        natord::compare_ignore_case(
            &a.file_name.to_string_lossy(),
            &b.file_name.to_string_lossy(),
        )
    });
    let pages: Vec<Page> = files
        .par_iter()
        .map(|file| {
            let Ok(img) = image::load_from_memory(&file.data) else {
                return Ok(Vec::new());
            };
            process(&img.to_rgb8(), size, right_to_left)
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();
    if pages.is_empty() {
        return Err(invalid("no readable page".into()));
    }
    let title = book
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    build(&title, &pages, size, right_to_left)
}

/// Crop the white margins, then fit the page into the screen. A double page
/// gives three pages, like `comically`: the whole spread rotated, then each
/// half in reading order.
fn process(img: &RgbImage, size: (u32, u32), right_to_left: bool) -> Result<Vec<Page>> {
    let page = auto_crop(img).unwrap_or((0, 0, img.width(), img.height()));
    let (x, y, width, height) = page;
    let regions = if width > height {
        let spread = imageops::crop_imm(img, x, y, width, height).to_image();
        let rotated = if right_to_left {
            imageops::rotate90(&spread)
        } else {
            imageops::rotate270(&spread)
        };
        let left = (x, y, width / 2, height);
        let right = (x + width / 2, y, width - width / 2, height);
        let (first, second) = if right_to_left {
            (right, left)
        } else {
            (left, right)
        };
        let full = (0, 0, rotated.width(), rotated.height());
        vec![
            fit(&rotated, full, size)?,
            fit(img, first, size)?,
            fit(img, second, size)?,
        ]
    } else {
        vec![fit(img, page, size)?]
    };
    Ok(regions)
}

/// Bounds of the content of a page without its white margins, or `None`
/// when there is nothing worth cropping.
fn auto_crop(img: &RgbImage) -> Option<Rect> {
    let (width, height) = img.dimensions();
    let luma = imageops::grayscale(img);
    let dark = |x: u32, y: u32| luma.get_pixel(x, y)[0] < WHITE_THRESHOLD;
    // A line is content when it holds more than a speck of dark pixels.
    let column = |x: u32| (0..height).filter(|&y| dark(x, y)).nth(2).is_some();
    let line = |y: u32| (0..width).filter(|&x| dark(x, y)).nth(2).is_some();
    let left = (0..width).find(|&x| column(x))?;
    let right = (0..width).rev().find(|&x| column(x))?;
    let top = (0..height).find(|&y| line(y))?;
    let bottom = (0..height).rev().find(|&y| line(y))?;
    if left >= right || top >= bottom {
        return None;
    }
    let worth = left >= MIN_MARGIN
        || width - 1 - right >= MIN_MARGIN
        || top >= MIN_MARGIN
        || height - 1 - bottom >= MIN_MARGIN;
    if !worth {
        return None;
    }
    let left = left.saturating_sub(SAFETY_MARGIN);
    let top = top.saturating_sub(SAFETY_MARGIN);
    let right = (right + SAFETY_MARGIN).min(width - 1);
    let bottom = (bottom + SAFETY_MARGIN).min(height - 1);
    Some((left, top, right - left + 1, bottom - top + 1))
}

/// Resize `region` of `img` to fit into `size`, keeping its proportions, and
/// encode it as JPEG.
fn fit(img: &RgbImage, region: Rect, (target_w, target_h): (u32, u32)) -> Result<Page> {
    let (x, y, width, height) = region;
    let ratio = (target_w as f32 / width as f32).min(target_h as f32 / height as f32);
    let new_w = ((width as f32 * ratio) as u32).clamp(1, target_w);
    let new_h = ((height as f32 * ratio) as u32).clamp(1, target_h);
    let filter = if ratio > 1.0 {
        fir::FilterType::CatmullRom
    } else {
        fir::FilterType::Lanczos3
    };
    let source = fir::images::ImageRef::new(
        img.width(),
        img.height(),
        img.as_raw(),
        fir::PixelType::U8x3,
    )
    .expect("rgb buffer matches its dimensions");
    let mut resized = fir::images::Image::new(new_w, new_h, fir::PixelType::U8x3);
    fir::Resizer::new()
        .resize(
            &source,
            &mut resized,
            &fir::ResizeOptions::new()
                .crop(x.into(), y.into(), width.into(), height.into())
                .resize_alg(fir::ResizeAlg::Convolution(filter)),
        )
        .expect("rgb source and destination are compatible");
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY).encode(
        resized.buffer(),
        new_w,
        new_h,
        image::ExtendedColorType::Rgb8,
    )?;
    Ok(Page {
        jpeg,
        width: new_w,
        height: new_h,
    })
}

const CONTAINER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#;

/// Package the pages as a fixed-layout EPUB 3 with the Kobo comic hints.
fn build(title: &str, pages: &[Page], (width, height): (u32, u32), rtl: bool) -> Result<Vec<u8>> {
    let title = escape(title);
    let mut manifest = String::new();
    let mut spine = String::new();
    let mut nav = String::new();
    let mut ncx = String::new();
    for i in 0..pages.len() {
        let n = i + 1;
        let image_props = if i == 0 {
            r#" properties="cover-image""#
        } else {
            ""
        };
        manifest.push_str(&format!(
            r#"    <item id="img{n}" href="Images/page{n:04}.jpg" media-type="image/jpeg"{image_props}/>
    <item id="page{n}" href="Text/page{n:04}.xhtml" media-type="application/xhtml+xml"/>
"#
        ));
        // The cover stands alone, then pages alternate like a printed book.
        let spread = match (i, (i % 2 == 1) == rtl) {
            (0, _) => "page-spread-center",
            (_, true) => "page-spread-right",
            (_, false) => "page-spread-left",
        };
        spine.push_str(&format!(
            "    <itemref idref=\"page{n}\" properties=\"{spread}\"/>\n"
        ));
        let label = if i == 0 {
            "Cover".to_owned()
        } else {
            format!("Page {n}")
        };
        nav.push_str(&format!(
            "      <li><a href=\"Text/page{n:04}.xhtml\">{label}</a></li>\n"
        ));
        ncx.push_str(&format!(
            r#"    <navPoint id="nav{n}" playOrder="{n}"><navLabel><text>{label}</text></navLabel><content src="Text/page{n:04}.xhtml"/></navPoint>
"#
        ));
    }
    let id = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        title.hash(&mut h);
        pages.len().hash(&mut h);
        format!("urn:calibrs:{:016x}", h.finish())
    };
    let (direction, writing) = if rtl {
        ("rtl", "horizontal-rl")
    } else {
        ("ltr", "horizontal-lr")
    };
    let opf = format!(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<package version="3.0" unique-identifier="BookID" xmlns="http://www.idpf.org/2007/opf">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>{title}</dc:title>
    <dc:language>en-US</dc:language>
    <dc:identifier id="BookID">{id}</dc:identifier>
    <meta property="dcterms:modified">2000-01-01T00:00:00Z</meta>
    <meta name="cover" content="img1"/>
    <meta name="fixed-layout" content="true"/>
    <meta name="original-resolution" content="{width}x{height}"/>
    <meta name="book-type" content="comic"/>
    <meta name="primary-writing-mode" content="{writing}"/>
    <meta name="zero-gutter" content="true"/>
    <meta name="zero-margin" content="true"/>
    <meta name="ke-border-color" content="#000000"/>
    <meta name="ke-border-width" content="0"/>
    <meta name="orientation-lock" content="none"/>
    <meta name="region-mag" content="true"/>
    <meta property="rendition:spread">landscape</meta>
    <meta property="rendition:layout">pre-paginated</meta>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
{manifest}  </manifest>
  <spine toc="ncx" page-progression-direction="{direction}">
{spine}  </spine>
</package>"##
    );
    let nav = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<head><title>{title}</title></head>
<body>
  <nav epub:type="toc">
    <ol>
{nav}    </ol>
  </nav>
</body>
</html>"#
    );
    let ncx = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
  <head><meta name="dtb:uid" content="{id}"/><meta name="dtb:depth" content="1"/></head>
  <docTitle><text>{title}</text></docTitle>
  <navMap>
{ncx}  </navMap>
</ncx>"#
    );

    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let deflated =
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("mimetype", stored)?;
    zip.write_all(b"application/epub+zip")?;
    for (name, content) in [
        ("META-INF/container.xml", CONTAINER),
        ("OEBPS/content.opf", opf.as_str()),
        ("OEBPS/nav.xhtml", nav.as_str()),
        ("OEBPS/toc.ncx", ncx.as_str()),
    ] {
        zip.start_file(name, deflated)?;
        zip.write_all(content.as_bytes())?;
    }
    for (i, page) in pages.iter().enumerate() {
        let n = i + 1;
        let (w, h) = (page.width, page.height);
        let xhtml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml">
<head>
  <title>Page {n}</title>
  <meta name="viewport" content="width={w}, height={h}"/>
</head>
<body style="margin:0;padding:0">
  <div><img src="../Images/page{n:04}.jpg" width="{w}" height="{h}" alt=""/></div>
</body>
</html>"#
        );
        zip.start_file(format!("OEBPS/Text/page{n:04}.xhtml"), deflated)?;
        zip.write_all(xhtml.as_bytes())?;
        // JPEG is already compressed.
        zip.start_file(format!("OEBPS/Images/page{n:04}.jpg"), stored)?;
        zip.write_all(&page.jpeg)?;
    }
    Ok(zip.finish()?.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn crops_white_margins() {
        let mut img = RgbImage::from_pixel(100, 80, Rgb([255, 255, 255]));
        for y in 20..60 {
            for x in 30..70 {
                img.put_pixel(x, y, Rgb([200, 0, 0]));
            }
        }
        assert_eq!(auto_crop(&img), Some((28, 18, 44, 44)));
        let full = RgbImage::from_pixel(50, 50, Rgb([10, 10, 10]));
        assert_eq!(auto_crop(&full), None);
        let blank = RgbImage::from_pixel(50, 50, Rgb([255, 255, 255]));
        assert_eq!(auto_crop(&blank), None);
    }

    #[test]
    fn double_pages_give_the_spread_then_both_halves() {
        let mut img = RgbImage::from_pixel(400, 300, Rgb([0, 0, 255]));
        for y in 0..300 {
            for x in 200..400 {
                img.put_pixel(x, y, Rgb([255, 0, 0]));
            }
        }
        let pages = process(&img, (300, 400), true).unwrap();
        assert_eq!(pages.len(), 3);
        // Spread rotated to portrait, filling the width.
        assert_eq!((pages[0].width, pages[0].height), (300, 400));
        // Manga: the right (red) half comes first.
        let first = image::load_from_memory(&pages[1].jpeg).unwrap().to_rgb8();
        let p = first.get_pixel(first.width() / 2, first.height() / 2);
        assert!(p[0] > 200 && p[2] < 60, "{p:?}");
        assert!(pages[1].width <= 300 && pages[1].height <= 400);
    }
}
