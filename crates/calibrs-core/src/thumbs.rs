//! Cover thumbnails stored in the cache directory.

use crate::Result;
use image::imageops::FilterType;
use std::path::{Path, PathBuf};

pub const THUMB_WIDTH: u32 = 320;
pub const THUMB_HEIGHT: u32 = 480;

/// FNV-1a: stable across Rust versions, unlike `DefaultHasher`.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Thumbnail location for a book file. Depends on the mtime so a modified
/// file gets a fresh cover.
pub fn thumbnail_path(covers_dir: &Path, book: &Path, mtime: i64) -> PathBuf {
    let key = format!("{}\0{mtime}", book.to_string_lossy());
    covers_dir.join(format!("{:016x}.jpg", fnv1a(key.as_bytes())))
}

/// Decode `bytes`, shrink to fit the thumbnail box and save as JPEG.
pub fn write_thumbnail(bytes: &[u8], dest: &Path) -> Result<()> {
    let img = image::load_from_memory(bytes)?;
    let img = if img.width() > THUMB_WIDTH || img.height() > THUMB_HEIGHT {
        img.resize(THUMB_WIDTH, THUMB_HEIGHT, FilterType::Lanczos3)
    } else {
        img
    };
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = dest.with_extension("tmp");
    let mut out = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
        .encode_image(&img.to_rgb8())?;
    drop(out);
    std::fs::rename(tmp, dest)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_is_stable_and_mtime_dependent() {
        let a = thumbnail_path(Path::new("/c"), Path::new("/b.cbz"), 1);
        assert_eq!(a, thumbnail_path(Path::new("/c"), Path::new("/b.cbz"), 1));
        assert_ne!(a, thumbnail_path(Path::new("/c"), Path::new("/b.cbz"), 2));
        assert_eq!(a.extension().unwrap(), "jpg");
    }

    #[test]
    fn thumbnail_is_resized_keeping_ratio() {
        let big = image::RgbImage::from_pixel(1000, 1500, image::Rgb([1, 2, 3]));
        let mut png = std::io::Cursor::new(Vec::new());
        big.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("sub/t.jpg");
        write_thumbnail(png.get_ref(), &dest).unwrap();
        let t = image::open(&dest).unwrap();
        assert_eq!((t.width(), t.height()), (THUMB_WIDTH, THUMB_HEIGHT));
    }

    #[test]
    fn invalid_image_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(write_thumbnail(b"nope", &dir.path().join("t.jpg")).is_err());
    }
}
