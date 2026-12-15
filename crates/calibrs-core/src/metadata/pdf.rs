//! PDF: Info dictionary + first page rendered with hayro (pure Rust).

use super::{Extracted, non_empty};
use crate::model::BookMeta;
use crate::{Error, Result};
use std::path::Path;

/// Decode a PDF text string: UTF-16BE with BOM, UTF-8 with BOM, else Latin-1
/// (close enough to PDFDocEncoding for titles).
pub(crate) fn decode_pdf_string(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(rest).into_owned()
    } else {
        bytes.iter().map(|&b| b as char).collect()
    }
}

/// Target height in pixels of the rendered first page.
const COVER_HEIGHT: f32 = 900.0;

pub fn extract(path: &Path) -> Result<Extracted> {
    use hayro::hayro_interpret::InterpreterSettings;
    use hayro::hayro_syntax::Pdf;
    use hayro::vello_cpu::color::palette::css::WHITE;
    use hayro::{PixmapSettings, RenderCache, RenderSettings, render};

    let data = std::fs::read(path)?;
    let pdf = Pdf::new(data).map_err(|e| Error::Invalid {
        path: path.to_owned(),
        reason: format!("{e:?}"),
    })?;
    let info = pdf.metadata();
    let text = |b: &Option<Box<[u8]>>| {
        b.as_deref()
            .map(decode_pdf_string)
            .and_then(|s| non_empty(&s))
    };
    let mut meta = BookMeta {
        title: text(&info.title),
        authors: text(&info.author)
            .map(|a| a.split([',', ';', '&']).filter_map(non_empty).collect())
            .unwrap_or_default(),
        description: text(&info.subject),
        page_count: Some(pdf.pages().len() as i64),
        ..Default::default()
    };

    // Fields hayro does not expose (publisher, language, dates, series).
    if let Some(extra) = super::pdf_write::read_fields(path) {
        meta.publisher = extra.publisher;
        meta.language = extra.language;
        meta.published_at = extra.published_at;
        meta.series = extra.series;
        meta.series_index = extra.series_index;
    }

    // Rendering may panic on exotic files: never let that take the scanner down.
    let cover = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let page = pdf.pages().first()?;
        let (_, h) = page.render_dimensions();
        let scale = if h > 0.0 {
            (COVER_HEIGHT / h).min(4.0)
        } else {
            1.0
        };
        let pixmap = render(
            page,
            &RenderCache::new(),
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                bg_color: WHITE,
            },
        );
        pixmap.into_png().ok()
    }))
    .ok()
    .flatten();

    Ok(Extracted { meta, cover })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn decodes_utf16_and_latin1() {
        assert_eq!(decode_pdf_string(&[0xFE, 0xFF, 0, b'H', 0, 0xE9]), "Hé");
        assert_eq!(decode_pdf_string(b"Caf\xe9"), "Café");
    }

    /// Minimal one-page PDF with an Info dictionary (xref offsets computed).
    pub(crate) fn minimal_pdf() -> Vec<u8> {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 150] /Contents 4 0 R >>",
            "<< /Length 35 >>\nstream\n1 0 0 rg 10 10 80 130 re f\nendstream",
            "<< /Title (Test Title) /Author (Jane Doe; John Roe) >>",
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
        );
        for off in offsets {
            out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R /Info 5 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    #[test]
    fn extract_minimal_pdf() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("doc.pdf");
        std::fs::write(&path, minimal_pdf()).unwrap();
        let ex = extract(&path).unwrap();
        assert_eq!(ex.meta.title.as_deref(), Some("Test Title"));
        assert_eq!(ex.meta.authors, ["Jane Doe", "John Roe"]);
        assert_eq!(ex.meta.page_count, Some(1));
        let cover = image::load_from_memory(&ex.cover.expect("cover rendered")).unwrap();
        assert!(cover.height() > cover.width());
    }
}
