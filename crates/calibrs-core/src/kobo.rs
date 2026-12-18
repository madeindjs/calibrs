//! The Kobo's own database, `.kobo/KoboReader.sqlite`: reading progress is
//! imported from it into the library's reading state, and the series of the
//! sideloaded books are written into it (the only change calibrs makes to it).

use crate::db::{BookQuery, Db};
use crate::device::{DeviceBook, match_key};
use crate::model::{Book, Format, ReadStatus};
use crate::{Error, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

/// Where the Kobo sees its internal storage; `ContentID`s of sideloaded books
/// are `file://` URLs below it.
const ONBOARD: &str = "file:///mnt/onboard/";

/// How far a book on the device has been read.
#[derive(Debug, Clone, PartialEq)]
pub struct KoboProgress {
    /// The book file, below the mount point.
    pub path: PathBuf,
    pub title: String,
    pub authors: Vec<String>,
    pub status: ReadStatus,
    /// Share read (0..1).
    pub fraction: f64,
    /// File of the EPUB where reading stopped, from the root of the archive.
    pub chapter: Option<String>,
    /// When the book was last read (seconds since the epoch).
    pub last_read: Option<i64>,
}

/// Read the progress of the books stored on the Kobo mounted at `mount`.
/// The database is copied first, so the device's own file is never locked.
pub fn read_progress(mount: &Path) -> Result<Vec<KoboProgress>> {
    let source = mount.join(".kobo/KoboReader.sqlite");
    if !source.is_file() {
        return Err(Error::NotFound);
    }
    let dir = tempfile::tempdir()?;
    let copy = dir.path().join("KoboReader.sqlite");
    std::fs::copy(&source, &copy)?;
    // The Kobo uses a write-ahead log: recent changes may only be there.
    for suffix in ["-wal", "-shm"] {
        let side = mount.join(format!(".kobo/KoboReader.sqlite{suffix}"));
        if side.is_file() {
            std::fs::copy(&side, dir.path().join(format!("KoboReader.sqlite{suffix}")))?;
        }
    }
    let conn = rusqlite::Connection::open(&copy)?;
    let mut st = conn.prepare(
        "SELECT ContentID, Title, Attribution, ReadStatus, ___PercentRead,
                ChapterIDBookmarked, DateLastRead
         FROM content WHERE ContentType = 6 AND ContentID LIKE 'file:///mnt/onboard/%'",
    )?;
    let rows = st.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<i64>>(3)?,
            r.get::<_, Option<f64>>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, Option<String>>(6)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, title, author, status, percent, chapter, last_read) = row?;
        let Some(rel) = id.strip_prefix(ONBOARD) else {
            continue;
        };
        out.push(KoboProgress {
            path: mount.join(rel),
            title: title.unwrap_or_default(),
            authors: author
                .filter(|a| !a.trim().is_empty())
                .into_iter()
                .collect(),
            status: match status {
                Some(1) => ReadStatus::Reading,
                Some(2) => ReadStatus::Read,
                _ => ReadStatus::Unread,
            },
            fraction: (percent.unwrap_or(0.0) / 100.0).clamp(0.0, 1.0),
            chapter: chapter.as_deref().and_then(chapter_file),
            last_read: last_read.as_deref().and_then(parse_timestamp),
        });
    }
    Ok(out)
}

/// Write the series of the books stored on the Kobo mounted at `mount` into its
/// database, and return how many books changed. Stock firmware never reads the
/// series of a sideloaded book from the file, so the driver of calibre fills it
/// in the same way.
///
/// The series is read from the file on the device (`device_books`). A book is
/// only touched when its file has a series that the database does not show yet;
/// a book the Kobo has not imported has no row and is updated on a later
/// connection.
pub fn write_series(mount: &Path, device_books: &[DeviceBook]) -> Result<usize> {
    let path = mount.join(".kobo/KoboReader.sqlite");
    if !path.is_file() {
        return Err(Error::NotFound);
    }
    let wanted: HashMap<String, (&str, Option<f32>)> = device_books
        .iter()
        .filter_map(|b| {
            let series = b
                .series
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())?;
            Some((content_id(mount, &b.path)?, (series, b.series_index)))
        })
        .collect();
    if wanted.is_empty() {
        return Ok(0);
    }

    let mut conn = rusqlite::Connection::open_with_flags(
        &path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    let columns: Vec<String> = conn
        .prepare("SELECT name FROM pragma_table_info('content')")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let has = |c: &str| columns.iter().any(|n| n == c);
    if !has("Series") || !has("SeriesNumber") {
        // Firmware too old to show series.
        return Ok(0);
    }
    let (has_id, has_float) = (has("SeriesID"), has("SeriesNumberFloat"));

    let tx = conn.transaction()?;
    let mut changed = 0;
    {
        let mut select = tx.prepare(
            "SELECT ContentID, Series, SeriesNumber FROM content
             WHERE ContentType = 6 AND ContentID LIKE 'file:///mnt/onboard/%'",
        )?;
        let rows = select
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut update = tx.prepare(&format!(
            "UPDATE content SET Series = ?1, SeriesNumber = ?2{}{}
             WHERE ContentType = 6 AND ContentID = ?4",
            if has_id { ", SeriesID = ?1" } else { "" },
            if has_float {
                ", SeriesNumberFloat = ?3"
            } else {
                ""
            },
        ))?;
        for (id, series, number) in rows {
            let Some(&(name, index)) = wanted.get(&nfc(&id)) else {
                continue;
            };
            let new_number = index.map(series_number);
            if series.as_deref() == Some(name) && number == new_number {
                continue;
            }
            update.execute(rusqlite::params![
                name,
                new_number,
                index.map_or(0.0, f64::from),
                id
            ])?;
            changed += 1;
        }
    }
    tx.commit()?;
    // Merge the write-ahead log into the database before the device is ejected.
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    Ok(changed)
}

/// `ContentID` the Kobo gives the file at `path`, below the mount point, in
/// NFC (see [`nfc`]).
fn content_id(mount: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(mount).ok()?;
    let parts: Vec<_> = rel
        .components()
        .map(|c| c.as_os_str().to_str())
        .collect::<Option<_>>()?;
    Some(nfc(&format!("{ONBOARD}{}", parts.join("/"))))
}

/// The Kobo stores file names composed (`é` is one character), while macOS
/// lists the files of the device decomposed (`e` and a combining accent):
/// names are compared in the composed form (NFC).
fn nfc(s: &str) -> String {
    s.nfc().collect()
}

/// `3.0` → `3`, `1.5` → `1.5`: how the Kobo shows a position in a series.
fn series_number(index: f32) -> String {
    if index.fract() == 0.0 {
        format!("{}", index as i64)
    } else {
        index.to_string()
    }
}

/// `OEBPS/Text/ch1.xhtml#kobo.31.3` → `OEBPS/Text/ch1.xhtml`: the `kobo.*` spans
/// only exist in the KEPUB, not in the library's EPUB.
fn chapter_file(bookmark: &str) -> Option<String> {
    let file = bookmark.rsplit("!!").next().unwrap_or(bookmark);
    let file = file.split('#').next().unwrap_or(file).trim();
    (!file.is_empty()).then(|| file.to_owned())
}

/// `2026-12-16T15:29:45Z` (UTC) → seconds since the epoch.
fn parse_timestamp(s: &str) -> Option<i64> {
    let num = |range: std::ops::Range<usize>| s.get(range)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, sec) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return None;
    }
    // Days from the civil date (Howard Hinnant's algorithm).
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (mo + if mo > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + mi * 60 + sec)
}

/// Import the progress read from a device into the library, and return how many
/// books changed. Books are matched like the "on device" tag: by title and first
/// author, as read from the file on the device (`device_books`).
///
/// A status only moves forward (unread → reading → read). A position is taken
/// when the book was read on the device more recently than in calibrs.
pub fn import_progress(
    db: &Db,
    progress: &[KoboProgress],
    device_books: &[DeviceBook],
) -> Result<usize> {
    let path_key = |p: &Path| nfc(&p.to_string_lossy());
    let on_device: HashMap<String, &DeviceBook> = device_books
        .iter()
        .map(|b| (path_key(&b.path), b))
        .collect();
    let mut library: HashMap<String, Vec<Book>> = HashMap::new();
    for book in db.books(&BookQuery::default())? {
        library
            .entry(match_key(&book.title, &book.authors))
            .or_default()
            .push(book);
    }
    db.transaction(|db| {
        let mut changed = 0;
        for p in progress.iter().filter(|p| p.status != ReadStatus::Unread) {
            let key = match on_device.get(&path_key(&p.path)) {
                Some(b) => match_key(&b.title, &b.authors),
                None => match_key(&p.title, &p.authors),
            };
            for book in library.get(&key).into_iter().flatten() {
                if import_one(db, book, p)? {
                    changed += 1;
                }
            }
        }
        Ok(changed)
    })
}

fn import_one(db: &Db, book: &Book, p: &KoboProgress) -> Result<bool> {
    let mut changed = false;
    let status = book.read_status.max(p.status);
    if status != book.read_status {
        db.set_read_status(book.id, status)?;
        changed = true;
    }
    if let Some(at) = p.last_read
        && db
            .reading_position_updated_at(book.id)?
            .is_none_or(|ours| at > ours)
        && let Some(location) = location(book, p)
    {
        db.set_reading_position_at(book.id, &location, p.fraction, at)?;
        changed = true;
    }
    Ok(changed)
}

/// Where the built-in reader should resume: the chapter for an EPUB (an empty
/// location resumes at `fraction`), the page for comics and PDFs. The device may
/// split or crop comic pages, so their page is estimated from the share read.
fn location(book: &Book, p: &KoboProgress) -> Option<String> {
    match book.format {
        Format::Epub => Some(p.chapter.clone().unwrap_or_default()),
        _ => {
            let pages = book.page_count.filter(|&n| n > 0)?;
            let page = (p.fraction * (pages - 1) as f64).round() as i64;
            Some(page.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::NewBook;
    use crate::model::{BookMeta, LibraryKind};

    /// A Kobo database with one sideloaded book being read, plus rows that are
    /// not sideloaded books: a chapter, and a book from the Kobo store.
    fn fake_kobo(mount: &Path) {
        std::fs::create_dir_all(mount.join(".kobo")).unwrap();
        let conn = rusqlite::Connection::open(mount.join(".kobo/KoboReader.sqlite")).unwrap();
        conn.execute_batch(
            "CREATE TABLE content (ContentID TEXT, ContentType TEXT, Title TEXT,
                Attribution TEXT, ReadStatus INTEGER, ___PercentRead INTEGER,
                ChapterIDBookmarked TEXT, DateLastRead TEXT);
             INSERT INTO content VALUES ('file:///mnt/onboard/calibrs/Dune.kepub.epub', '6',
                 'Dune', 'Frank Herbert', 1, 42, 'OEBPS/ch3.xhtml#kobo.31.3',
                 '2026-12-16T15:29:45Z');
             INSERT INTO content VALUES ('file:///mnt/onboard/calibrs/Dune.kepub.epub!!c.xhtml',
                 '9', 'c', '', 1, 50, '', NULL);
             INSERT INTO content VALUES ('0a1b2c3d-store', '6', 'Store', 'X', 1, 50, '', NULL);",
        )
        .unwrap();
    }

    #[test]
    fn reads_sideloaded_books() {
        let dir = tempfile::tempdir().unwrap();
        fake_kobo(dir.path());
        let progress = read_progress(dir.path()).unwrap();
        assert_eq!(
            progress,
            vec![KoboProgress {
                path: dir.path().join("calibrs/Dune.kepub.epub"),
                title: "Dune".into(),
                authors: vec!["Frank Herbert".into()],
                status: ReadStatus::Reading,
                fraction: 0.42,
                chapter: Some("OEBPS/ch3.xhtml".into()),
                last_read: Some(1_797_434_985),
            }]
        );
    }

    fn device_book(
        mount: &Path,
        rel: &str,
        series: Option<&str>,
        index: Option<f32>,
    ) -> DeviceBook {
        DeviceBook {
            path: mount.join(rel),
            title: rel.into(),
            authors: vec![],
            series: series.map(str::to_owned),
            series_index: index,
            format: Format::Epub,
            size: 0,
            mtime: 0,
            cover: None,
        }
    }

    #[test]
    fn writes_series_of_sideloaded_books() {
        let dir = tempfile::tempdir().unwrap();
        let mount = dir.path();
        std::fs::create_dir_all(mount.join(".kobo")).unwrap();
        let db = mount.join(".kobo/KoboReader.sqlite");
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE content (ContentID TEXT, ContentType TEXT, Series TEXT,
                SeriesNumber TEXT, SeriesID TEXT, SeriesNumberFloat REAL);
             INSERT INTO content VALUES ('file:///mnt/onboard/calibrs/Dune.kepub.epub', '6',
                 NULL, NULL, NULL, 0);
             INSERT INTO content VALUES ('file:///mnt/onboard/calibrs/Dune.kepub.epub!!c.xhtml',
                 '9', NULL, NULL, NULL, 0);
             INSERT INTO content VALUES ('file:///mnt/onboard/calibrs/Akira 1.5.kepub.epub', '6',
                 NULL, NULL, NULL, 0);
             INSERT INTO content VALUES ('file:///mnt/onboard/calibrs/Solo.kepub.epub', '6',
                 'Kept', '2', 'Kept', 2);",
        )
        .unwrap();
        drop(conn);

        let books = [
            device_book(mount, "calibrs/Dune.kepub.epub", Some("Dune"), Some(1.0)),
            device_book(
                mount,
                "calibrs/Akira 1.5.kepub.epub",
                Some("Akira"),
                Some(1.5),
            ),
            // No series in the file: the database is left alone.
            device_book(mount, "calibrs/Solo.kepub.epub", None, None),
            // Not imported by the Kobo yet.
            device_book(mount, "calibrs/New.kepub.epub", Some("New"), Some(1.0)),
        ];
        assert_eq!(write_series(mount, &books).unwrap(), 2);
        assert_eq!(write_series(mount, &books).unwrap(), 0, "nothing new");

        let conn = rusqlite::Connection::open(&db).unwrap();
        type Row = (Option<String>, Option<String>, Option<String>, f64);
        let series: Vec<Row> = conn
            .prepare(
                "SELECT Series, SeriesNumber, SeriesID, SeriesNumberFloat
                 FROM content ORDER BY rowid",
            )
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let series: Vec<_> = series
            .iter()
            .map(|r| (r.0.as_deref(), r.1.as_deref(), r.2.as_deref(), r.3))
            .collect();
        assert_eq!(
            series,
            vec![
                (Some("Dune"), Some("1"), Some("Dune"), 1.0),
                (None, None, None, 0.0),
                (Some("Akira"), Some("1.5"), Some("Akira"), 1.5),
                (Some("Kept"), Some("2"), Some("Kept"), 2.0),
            ]
        );
    }

    #[test]
    fn matches_decomposed_file_names() {
        let dir = tempfile::tempdir().unwrap();
        let mount = dir.path();
        std::fs::create_dir_all(mount.join(".kobo")).unwrap();
        let db = mount.join(".kobo/KoboReader.sqlite");
        // The Kobo stores "défilé" composed...
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute_batch(
                "CREATE TABLE content (ContentID TEXT, ContentType TEXT, Series TEXT, SeriesNumber TEXT);
                 INSERT INTO content VALUES ('file:///mnt/onboard/calibrs/Un d\u{e9}fil\u{e9}.kepub.epub', '6', NULL, NULL);",
            )
            .unwrap();
        // ...while macOS lists it decomposed.
        let books = [device_book(
            mount,
            "calibrs/Un de\u{301}file\u{301}.kepub.epub",
            Some("Le Cycle des Robots"),
            Some(2.0),
        )];
        assert_eq!(write_series(mount, &books).unwrap(), 1);
    }

    #[test]
    fn writes_series_without_the_newer_columns() {
        let dir = tempfile::tempdir().unwrap();
        let mount = dir.path();
        std::fs::create_dir_all(mount.join(".kobo")).unwrap();
        let db = mount.join(".kobo/KoboReader.sqlite");
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute_batch(
                "CREATE TABLE content (ContentID TEXT, ContentType TEXT, Series TEXT, SeriesNumber TEXT);
                 INSERT INTO content VALUES ('file:///mnt/onboard/Dune.kepub.epub', '6', NULL, NULL);",
            )
            .unwrap();
        let books = [device_book(
            mount,
            "Dune.kepub.epub",
            Some("Dune"),
            Some(3.0),
        )];
        assert_eq!(write_series(mount, &books).unwrap(), 1);
        let got: (String, String) = rusqlite::Connection::open(&db)
            .unwrap()
            .query_row("SELECT Series, SeriesNumber FROM content", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(got, ("Dune".into(), "3".into()));
    }

    #[test]
    fn no_database_is_not_found() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(read_progress(dir.path()), Err(Error::NotFound)));
    }

    #[test]
    fn parses_kobo_timestamps() {
        assert_eq!(parse_timestamp("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_timestamp("2000-03-01T12:30:15Z"), Some(951_913_815));
        assert_eq!(
            parse_timestamp("2026-12-16T15:29:45.123"),
            Some(1_797_434_985)
        );
        assert_eq!(parse_timestamp("garbage"), None);
    }

    #[test]
    fn chapter_drops_kobo_spans() {
        assert_eq!(
            chapter_file("a/b.html#kobo.1.2:4").as_deref(),
            Some("a/b.html")
        );
        assert_eq!(
            chapter_file("x.kepub.epub!!OPS/c.xhtml").as_deref(),
            Some("OPS/c.xhtml")
        );
        assert_eq!(chapter_file(""), None);
    }

    fn progress(title: &str, status: ReadStatus, fraction: f64, at: i64) -> KoboProgress {
        KoboProgress {
            path: PathBuf::from(format!("/kobo/{title}.kepub.epub")),
            title: title.into(),
            authors: vec!["Frank Herbert".into()],
            status,
            fraction,
            chapter: Some("OEBPS/ch3.xhtml".into()),
            last_read: Some(at),
        }
    }

    fn library(db: &Db, title: &str, format: Format, pages: Option<i64>) -> Book {
        let lib = db
            .add_library(
                title,
                Path::new(&format!("/lib/{title}")),
                LibraryKind::Books,
            )
            .unwrap();
        let id = db
            .upsert_book(&NewBook {
                library_id: lib,
                path: PathBuf::from(format!("/lib/{title}/{title}.{}", format.as_str())),
                format: Some(format),
                title: title.into(),
                meta: BookMeta {
                    authors: vec!["Frank Herbert".into()],
                    page_count: pages,
                    ..Default::default()
                },
                ..Default::default()
            })
            .unwrap();
        db.book(id).unwrap()
    }

    #[test]
    fn imports_status_and_position() {
        let db = Db::open_in_memory().unwrap();
        let epub = library(&db, "Dune", Format::Epub, None);
        let comic = library(&db, "Akira", Format::Cbz, Some(201));
        let other = library(&db, "Other", Format::Epub, None);
        let p = [
            progress("Dune", ReadStatus::Reading, 0.42, 1000),
            progress("Akira", ReadStatus::Read, 0.5, 1000),
        ];
        assert_eq!(import_progress(&db, &p, &[]).unwrap(), 2);

        assert_eq!(db.book(epub.id).unwrap().read_status, ReadStatus::Reading);
        assert_eq!(
            db.reading_position(epub.id).unwrap(),
            Some(("OEBPS/ch3.xhtml".into(), 0.42))
        );
        assert_eq!(db.book(comic.id).unwrap().read_status, ReadStatus::Read);
        assert_eq!(
            db.reading_position(comic.id).unwrap(),
            Some(("100".into(), 0.5))
        );
        assert_eq!(db.book(other.id).unwrap().read_status, ReadStatus::Unread);

        assert_eq!(import_progress(&db, &p, &[]).unwrap(), 0, "nothing new");
    }

    #[test]
    fn keeps_newer_local_progress_and_never_moves_status_back() {
        let db = Db::open_in_memory().unwrap();
        let book = library(&db, "Dune", Format::Epub, None);
        db.set_read_status(book.id, ReadStatus::Read).unwrap();
        db.set_reading_position_at(book.id, "epubcfi(/6/8!/4)", 0.9, 2000)
            .unwrap();
        let p = [progress("Dune", ReadStatus::Reading, 0.42, 1000)];
        assert_eq!(import_progress(&db, &p, &[]).unwrap(), 0);
        assert_eq!(db.book(book.id).unwrap().read_status, ReadStatus::Read);
        assert_eq!(
            db.reading_position(book.id).unwrap(),
            Some(("epubcfi(/6/8!/4)".into(), 0.9))
        );

        let p = [progress("Dune", ReadStatus::Reading, 0.95, 3000)];
        assert_eq!(import_progress(&db, &p, &[]).unwrap(), 1);
        assert_eq!(db.book(book.id).unwrap().read_status, ReadStatus::Read);
        assert_eq!(
            db.reading_position(book.id).unwrap(),
            Some(("OEBPS/ch3.xhtml".into(), 0.95))
        );
    }

    #[test]
    fn matches_by_the_metadata_of_the_file_on_the_device() {
        let db = Db::open_in_memory().unwrap();
        let book = library(&db, "Dune", Format::Epub, None);
        // The Kobo shows another title, but the file itself is "Dune".
        let mut p = progress("Dune", ReadStatus::Reading, 0.1, 1000);
        p.title = "Dune (Kobo)".into();
        let on_device = DeviceBook {
            path: p.path.clone(),
            title: "Dune".into(),
            authors: vec!["Frank Herbert".into()],
            series: None,
            series_index: None,
            format: Format::Epub,
            size: 0,
            mtime: 0,
            cover: None,
        };
        assert_eq!(import_progress(&db, &[p], &[on_device]).unwrap(), 1);
        assert_eq!(db.book(book.id).unwrap().read_status, ReadStatus::Reading);
    }
}
