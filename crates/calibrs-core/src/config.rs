//! Application paths and user configuration (TOML).

use crate::device::ComicProfile;
use crate::model::{Format, PageBackground, ReaderKind, SortBy};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Where calibrs stores its files. `CALIBRS_HOME` overrides everything
/// (handy for tests and portable installs).
#[derive(Debug, Clone)]
pub struct Paths {
    pub db: PathBuf,
    pub covers: PathBuf,
    pub config: PathBuf,
}

impl Paths {
    pub fn in_dir(dir: &Path) -> Self {
        Paths {
            db: dir.join("library.db"),
            covers: dir.join("covers"),
            config: dir.join("config.toml"),
        }
    }

    pub fn detect() -> Result<Self> {
        if let Some(home) = std::env::var_os("CALIBRS_HOME") {
            return Ok(Self::in_dir(Path::new(&home)));
        }
        let dirs = directories::ProjectDirs::from("", "", "calibrs")
            .ok_or_else(|| Error::Config("no home directory".into()))?;
        Ok(Paths {
            db: dirs.data_dir().join("library.db"),
            covers: dirs.cache_dir().join("covers"),
            config: dirs.config_dir().join("config.toml"),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// External reader command per format (`epub`, `cbz`, `cbr`, `pdf`).
    /// `{}` is replaced by the file path; without it the path is appended.
    /// Formats without an entry use the system default application.
    pub readers: BTreeMap<String, String>,
    /// Formats opened with `readers` (or the system default) instead of the built-in
    /// reader, by format (`epub = "external"`). Missing formats use the built-in one.
    pub reader_kinds: BTreeMap<String, ReaderKind>,
    /// Width of the cover cards in the grid, in logical pixels.
    pub card_width: f32,
    /// Order of the books and series in the grid.
    pub sort: SortBy,
    /// Pages of the book shown behind its details and the hovered card.
    pub page_background: PageBackground,
    /// Rescan libraries automatically when files change on disk.
    pub watch: bool,
    /// Flag EPUB 2 books on their cover and offer to upgrade them to EPUB 3.
    pub propose_epub3: bool,
    /// Flag CBR books on their cover and offer to convert them to CBZ.
    pub propose_cbz: bool,
    /// Columns shown in the metadata table (empty = defaults).
    pub table_columns: Vec<String>,
    /// How comics were last prepared for each Kobo, by serial number
    /// (`default` for a device without one).
    pub kobo_comics: BTreeMap<String, ComicProfile>,
    /// Import read status and reading positions from a connected Kobo.
    pub kobo_sync_progress: bool,
    /// Write the series of the books on a connected Kobo into its database.
    pub kobo_sync_series: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            readers: BTreeMap::new(),
            reader_kinds: BTreeMap::new(),
            card_width: 170.0,
            sort: SortBy::Title,
            page_background: PageBackground::Scrolling,
            watch: true,
            propose_epub3: false,
            propose_cbz: false,
            table_columns: Vec::new(),
            kobo_comics: BTreeMap::new(),
            kobo_sync_progress: false,
            kobo_sync_series: false,
        }
    }
}

impl Config {
    /// Where books of `format` open.
    pub fn reader_kind(&self, format: Format) -> ReaderKind {
        self.reader_kinds
            .get(format.as_str())
            .copied()
            .unwrap_or_default()
    }

    pub fn set_reader_kind(&mut self, format: Format, kind: ReaderKind) {
        if kind == ReaderKind::default() {
            self.reader_kinds.remove(format.as_str());
        } else {
            self.reader_kinds.insert(format.as_str().to_owned(), kind);
        }
    }

    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(s) => toml::from_str(&s).map_err(|e| Error::Config(e.to_string())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let s = toml::to_string_pretty(self).map_err(|e| Error::Config(e.to_string()))?;
        std::fs::write(path, s)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            Config::load(&dir.path().join("nope.toml")).unwrap(),
            Config::default()
        );
    }

    #[test]
    fn roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a/config.toml");
        let mut c = Config {
            card_width: 200.0,
            ..Default::default()
        };
        c.set_reader_kind(Format::Pdf, ReaderKind::External);
        c.readers.insert("cbz".into(), "mcomix {}".into());
        c.kobo_comics.insert(
            "N4282412345678".into(),
            ComicProfile {
                model: None,
                width: 1000,
                height: 1400,
                color: true,
            },
        );
        c.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), c);
    }

    #[test]
    fn partial_file_uses_defaults() {
        let c: Config = toml::from_str("[readers]\nepub = \"foliate\"").unwrap();
        assert_eq!(c.readers["epub"], "foliate");
        assert_eq!(c.card_width, Config::default().card_width);
        assert_eq!(c.reader_kind(Format::Cbz), ReaderKind::Builtin);
        let c: Config = toml::from_str("[reader_kinds]\npdf = \"external\"").unwrap();
        assert_eq!(c.reader_kind(Format::Pdf), ReaderKind::External);
        assert_eq!(c.reader_kind(Format::Epub), ReaderKind::Builtin);
    }
}
