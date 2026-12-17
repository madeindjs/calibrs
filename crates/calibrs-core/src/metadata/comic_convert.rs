//! Convert a CBR (RAR) archive into a CBZ so its metadata becomes writable.
//!
//! The CBZ is built next to the original under a temporary name, read back
//! and verified, then renamed into place. The CBR is only deleted by the
//! caller once the database points at the new file.

use super::comic::extract_cbz;
use super::is_image_name;
use crate::{Error, Result};
use std::io::Write;
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;

/// Sink for the entries of the archive being converted.
pub(crate) struct CbzWriter {
    zip: zip::ZipWriter<std::fs::File>,
    count: usize,
}

impl CbzWriter {
    pub(crate) fn add(&mut self, name: &str, data: &[u8]) -> Result<()> {
        // Pages are already compressed: storing them is faster and not larger.
        let method = if is_image_name(name) {
            zip::CompressionMethod::Stored
        } else {
            zip::CompressionMethod::Deflated
        };
        self.zip.start_file(
            name,
            SimpleFileOptions::default().compression_method(method),
        )?;
        self.zip.write_all(data)?;
        self.count += 1;
        Ok(())
    }
}

/// Where the CBZ replacing `path` will live.
pub fn cbz_path(path: &Path) -> PathBuf {
    path.with_extension("cbz")
}

/// Build `<name>.cbz` from the entries `fill` adds. Fails if the target exists
/// or the result cannot be read back with the same number of entries.
pub(crate) fn build_cbz(
    path: &Path,
    fill: impl FnOnce(&mut CbzWriter) -> Result<()>,
) -> Result<PathBuf> {
    let target = cbz_path(path);
    if target.exists() {
        return Err(Error::Invalid {
            path: path.to_owned(),
            reason: format!("{} already exists", target.display()),
        });
    }
    let file_name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = target.with_file_name(format!(".{file_name}.calibrs-tmp"));
    let result = (|| -> Result<()> {
        let mut out = CbzWriter {
            zip: zip::ZipWriter::new(std::fs::File::create(&tmp)?),
            count: 0,
        };
        fill(&mut out)?;
        let expected = out.count;
        let file = out.zip.finish()?;
        crate::sync::sync_file(&file)?;
        drop(file);

        let invalid = |reason: &str| Error::Invalid {
            path: path.to_owned(),
            reason: reason.into(),
        };
        if expected == 0 {
            return Err(invalid("archive is empty"));
        }
        let written = zip::ZipArchive::new(std::fs::File::open(&tmp)?)?.len();
        if written != expected {
            return Err(invalid("conversion check failed"));
        }
        extract_cbz(&tmp)?;
        std::fs::rename(&tmp, &target)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result.map(|()| target)
}

/// Convert the RAR archive at `path` into a sibling `.cbz`; returns its path.
#[cfg(feature = "cbr")]
pub fn convert_cbr(path: &Path) -> Result<PathBuf> {
    let invalid = |e: unrar::error::UnrarError| Error::Invalid {
        path: path.to_owned(),
        reason: e.to_string(),
    };
    build_cbz(path, |out| {
        let mut archive = unrar::Archive::new(path)
            .open_for_processing()
            .map_err(invalid)?;
        while let Some(header) = archive.read_header().map_err(invalid)? {
            let entry = header.entry();
            archive = if entry.is_file() {
                let name = entry.filename.to_string_lossy().replace('\\', "/");
                let (data, rest) = header.read().map_err(invalid)?;
                out.add(&name, &data)?;
                rest
            } else {
                header.skip().map_err(invalid)?
            };
        }
        Ok(())
    })
}

#[cfg(not(feature = "cbr"))]
pub fn convert_cbr(path: &Path) -> Result<PathBuf> {
    Err(Error::Unsupported(path.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::testutil::png;

    #[test]
    fn builds_a_readable_cbz() {
        let dir = tempfile::tempdir().unwrap();
        let cbr = dir.path().join("x.cbr");
        let (p1, p2) = (png([1, 1, 1]), png([2, 2, 2]));
        let target = build_cbz(&cbr, |w| {
            w.add("b.png", &p2)?;
            w.add("a.png", &p1)?;
            w.add(
                "ComicInfo.xml",
                b"<ComicInfo><Series>Akira</Series></ComicInfo>",
            )
        })
        .unwrap();
        assert_eq!(target, dir.path().join("x.cbz"));
        let ex = extract_cbz(&target).unwrap();
        assert_eq!(ex.meta.series.as_deref(), Some("Akira"));
        assert_eq!(ex.cover, Some(p1));
        assert_eq!(ex.meta.page_count, Some(2));
        assert!(!dir.path().join(".x.cbz.calibrs-tmp").exists());
    }

    #[test]
    fn refuses_to_overwrite_and_cleans_up_failures() {
        let dir = tempfile::tempdir().unwrap();
        let cbr = dir.path().join("x.cbr");
        std::fs::write(dir.path().join("x.cbz"), b"mine").unwrap();
        assert!(build_cbz(&cbr, |w| w.add("a.png", &png([1, 1, 1]))).is_err());
        assert_eq!(std::fs::read(dir.path().join("x.cbz")).unwrap(), b"mine");

        std::fs::remove_file(dir.path().join("x.cbz")).unwrap();
        assert!(build_cbz(&cbr, |_| Err(Error::NotFound)).is_err());
        assert!(build_cbz(&cbr, |_| Ok(())).is_err()); // empty
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
