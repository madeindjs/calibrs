//! Queries on the library database.

use super::{Db, sort_key};
use crate::model::*;
use crate::{Error, Result};
use rusqlite::types::Value;
use rusqlite::{OptionalExtension, Row, params, params_from_iter};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// A book as produced by the scanner, ready to be stored.
#[derive(Debug, Clone, Default)]
pub struct NewBook {
    pub library_id: Id,
    pub path: PathBuf,
    pub format: Option<Format>,
    pub size: i64,
    pub mtime: i64,
    pub title: String,
    pub series: Option<String>,
    pub meta: BookMeta,
    pub cover_path: Option<PathBuf>,
}

/// Filters for listing books.
#[derive(Debug, Clone, Default)]
pub struct BookQuery {
    pub scope: Scope,
    pub series_id: Option<Id>,
    /// Only books that belong to no series.
    pub no_series: bool,
    pub author: Option<String>,
    pub search: Option<String>,
    pub sort: SortBy,
}

const BOOK_COLUMNS: &str = "
    b.id, b.library_id, b.series_id, s.name, b.path, b.format, b.size, b.mtime, b.title,
    b.series_index, b.volume, b.chapter, b.description, b.language, b.publisher,
    b.published_at, b.page_count, b.cover_path, b.read_status, b.added_at, b.meta_locked,
    (SELECT group_concat(name, char(31)) FROM (
        SELECT a.name FROM book_authors ba JOIN authors a ON a.id = ba.author_id
        WHERE ba.book_id = b.id ORDER BY ba.position)) AS authors,
    b.epub_version,
    (SELECT fraction FROM reading_positions rp WHERE rp.book_id = b.id)";

const SERIES_ORDER: &str =
    "b.series_index IS NULL, b.series_index, b.chapter IS NULL, b.chapter, b.title COLLATE natsort";

fn path_to_sql(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn book_from_row(r: &Row) -> rusqlite::Result<Book> {
    let authors: Option<String> = r.get(21)?;
    Ok(Book {
        id: r.get(0)?,
        library_id: r.get(1)?,
        series_id: r.get(2)?,
        series_name: r.get(3)?,
        path: PathBuf::from(r.get::<_, String>(4)?),
        format: Format::parse(&r.get::<_, String>(5)?).unwrap_or(Format::Epub),
        size: r.get(6)?,
        mtime: r.get(7)?,
        title: r.get(8)?,
        series_index: r.get::<_, Option<f64>>(9)?.map(|v| v as f32),
        volume: r.get::<_, Option<f64>>(10)?.map(|v| v as f32),
        chapter: r.get::<_, Option<f64>>(11)?.map(|v| v as f32),
        description: r.get(12)?,
        language: r.get(13)?,
        publisher: r.get(14)?,
        published_at: r.get(15)?,
        page_count: r.get(16)?,
        cover_path: r.get::<_, Option<String>>(17)?.map(PathBuf::from),
        read_status: ReadStatus::parse(&r.get::<_, String>(18)?).unwrap_or_default(),
        added_at: r.get(19)?,
        meta_locked: r.get(20)?,
        epub_version: r.get(22)?,
        progress: r.get(23)?,
        authors: split_authors(authors),
    })
}

/// Split a `group_concat(name, char(31))` of author names.
fn split_authors(names: Option<String>) -> Vec<String> {
    names
        .map(|a| a.split('\u{1f}').map(str::to_owned).collect())
        .unwrap_or_default()
}

fn series_from_row(r: &Row) -> rusqlite::Result<Series> {
    Ok(Series {
        id: r.get(0)?,
        library_id: r.get(1)?,
        name: r.get(2)?,
        description: r.get(3)?,
        locked: r.get(4)?,
        cover_path: r.get::<_, Option<String>>(5)?.map(PathBuf::from),
        book_count: r.get(6)?,
        read_count: r.get(7)?,
        upgradable_count: r.get(8)?,
        convertible_count: r.get(9)?,
        authors: split_authors(r.get(10)?),
    })
}

fn library_from_row(r: &Row) -> rusqlite::Result<Library> {
    Ok(Library {
        id: r.get(0)?,
        name: r.get(1)?,
        root_path: PathBuf::from(r.get::<_, String>(2)?),
        kind: LibraryKind::parse(&r.get::<_, String>(3)?).unwrap_or_default(),
        last_scan_at: r.get(4)?,
        organize_format: r.get(5)?,
        hidden: r.get(6)?,
    })
}

/// Turn free user input into a safe FTS5 prefix query (all terms required).
fn fts_query(input: &str) -> Option<String> {
    let terms: Vec<String> = input
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(|t| format!("\"{t}\"*"))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

fn author_sort_name(name: &str) -> String {
    match name.trim().rsplit_once(' ') {
        Some((first, last)) => format!("{last} {first}"),
        None => name.trim().to_owned(),
    }
}

impl Db {
    /// Run `f` inside a single write transaction.
    pub fn transaction<T>(&self, f: impl FnOnce(&Db) -> Result<T>) -> Result<T> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        match f(self) {
            Ok(v) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(v)
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    // ---- libraries -------------------------------------------------------

    pub fn add_library(&self, name: &str, root: &Path, kind: LibraryKind) -> Result<Id> {
        self.conn.execute(
            "INSERT INTO libraries (name, root_path, kind) VALUES (?1, ?2, ?3)",
            params![name, path_to_sql(root), kind.as_str()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn libraries(&self) -> Result<Vec<Library>> {
        let mut st = self.conn.prepare(
            "SELECT id, name, root_path, kind, last_scan_at, organize_format, hidden FROM libraries ORDER BY name COLLATE natsort",
        )?;
        let rows = st.query_map([], library_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn library(&self, id: Id) -> Result<Library> {
        self.conn
            .query_row(
                "SELECT id, name, root_path, kind, last_scan_at, organize_format, hidden FROM libraries WHERE id = ?1",
                [id],
                library_from_row,
            )
            .optional()?
            .ok_or(Error::NotFound)
    }

    pub fn remove_library(&self, id: Id) -> Result<()> {
        self.conn
            .execute("DELETE FROM libraries WHERE id = ?1", [id])?;
        self.conn.execute(
            "DELETE FROM authors WHERE id NOT IN (SELECT author_id FROM book_authors)",
            [],
        )?;
        Ok(())
    }

    /// Set (or clear, when blank) the library's file organization format.
    pub fn set_library_format(&self, id: Id, format: Option<&str>) -> Result<()> {
        let format = format.filter(|f| !f.trim().is_empty());
        self.conn.execute(
            "UPDATE libraries SET organize_format = ?2 WHERE id = ?1",
            params![id, format],
        )?;
        Ok(())
    }

    /// Hide the library from the combined views, or show it again.
    pub fn set_library_hidden(&self, id: Id, hidden: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE libraries SET hidden = ?2 WHERE id = ?1",
            params![id, hidden],
        )?;
        Ok(())
    }

    pub fn mark_scanned(&self, id: Id) -> Result<()> {
        self.conn.execute(
            "UPDATE libraries SET last_scan_at = unixepoch() WHERE id = ?1",
            [id],
        )?;
        Ok(())
    }

    // ---- scanner support -------------------------------------------------

    /// Known files of a library: path -> (mtime, size).
    pub fn file_states(&self, library_id: Id) -> Result<HashMap<PathBuf, (i64, i64)>> {
        let mut st = self.conn.prepare(
            "SELECT path,
                    CASE WHEN format = 'epub' AND epub_version IS NULL THEN -1 ELSE mtime END,
                    size
             FROM books WHERE library_id = ?1",
        )?;
        let rows = st.query_map([library_id], |r| {
            Ok((
                PathBuf::from(r.get::<_, String>(0)?),
                (r.get(1)?, r.get(2)?),
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn delete_book_by_path(&self, path: &Path) -> Result<()> {
        self.conn
            .execute("DELETE FROM books WHERE path = ?1", [path_to_sql(path)])?;
        Ok(())
    }

    /// Remove series without books (unless locked) and orphan authors.
    pub fn prune(&self) -> Result<()> {
        self.conn.execute(
            "DELETE FROM series WHERE locked = 0 AND id NOT IN
                (SELECT series_id FROM books WHERE series_id IS NOT NULL)",
            [],
        )?;
        self.conn.execute(
            "DELETE FROM authors WHERE id NOT IN (SELECT author_id FROM book_authors)",
            [],
        )?;
        Ok(())
    }

    fn series_id_for(&self, library_id: Id, name: &str) -> Result<Option<Id>> {
        let key = sort_key(name);
        if key.is_empty() {
            return Ok(None);
        }
        self.conn.execute(
            "INSERT INTO series (library_id, name, sort_name) VALUES (?1, ?2, ?3)
             ON CONFLICT (library_id, sort_name) DO NOTHING",
            params![library_id, name.trim(), key],
        )?;
        Ok(Some(self.conn.query_row(
            "SELECT id FROM series WHERE library_id = ?1 AND sort_name = ?2",
            params![library_id, key],
            |r| r.get(0),
        )?))
    }

    fn set_authors(&self, book_id: Id, authors: &[String]) -> Result<()> {
        self.conn
            .execute("DELETE FROM book_authors WHERE book_id = ?1", [book_id])?;
        for (pos, name) in authors
            .iter()
            .map(|a| a.trim())
            .filter(|a| !a.is_empty())
            .enumerate()
        {
            self.conn.execute(
                "INSERT INTO authors (name, sort_name) VALUES (?1, ?2) ON CONFLICT (name) DO NOTHING",
                params![name, author_sort_name(name)],
            )?;
            self.conn.execute(
                "INSERT OR IGNORE INTO book_authors (book_id, author_id, position)
                 SELECT ?1, id, ?2 FROM authors WHERE name = ?3",
                params![book_id, pos as i64, name],
            )?;
        }
        Ok(())
    }

    fn reindex(&self, book_id: Id) -> Result<()> {
        self.conn
            .execute("DELETE FROM books_fts WHERE rowid = ?1", [book_id])?;
        self.conn.execute(
            "INSERT INTO books_fts (rowid, title, authors, series)
             SELECT b.id, b.title,
                (SELECT group_concat(a.name, ' ') FROM book_authors ba
                   JOIN authors a ON a.id = ba.author_id WHERE ba.book_id = b.id),
                s.name
             FROM books b LEFT JOIN series s ON s.id = b.series_id WHERE b.id = ?1",
            [book_id],
        )?;
        Ok(())
    }

    /// Insert or update a scanned book. Books whose metadata was edited by the
    /// user (`meta_locked`) only get their file related fields refreshed.
    pub fn upsert_book(&self, b: &NewBook) -> Result<Id> {
        let path = path_to_sql(&b.path);
        let format = b
            .format
            .or_else(|| Format::from_path(&b.path))
            .ok_or_else(|| Error::Unsupported(b.path.clone()))?;
        let cover = b.cover_path.as_deref().map(path_to_sql);
        let existing: Option<(Id, bool)> = self
            .conn
            .query_row(
                "SELECT id, meta_locked FROM books WHERE path = ?1",
                [&path],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;

        if let Some((id, true)) = existing {
            self.conn.execute(
                "UPDATE books SET format = ?2, size = ?3, mtime = ?4, cover_path = ?5,
                    page_count = coalesce(?6, page_count),
                    epub_version = coalesce(?7, epub_version), updated_at = unixepoch()
                 WHERE id = ?1",
                params![
                    id,
                    format.as_str(),
                    b.size,
                    b.mtime,
                    cover,
                    b.meta.page_count,
                    b.meta.epub_version
                ],
            )?;
            return Ok(id);
        }

        let series_id = match &b.series {
            Some(name) => self.series_id_for(b.library_id, name)?,
            None => None,
        };
        let m = &b.meta;
        let series_index = m.series_index.or(m.chapter).or(m.volume);
        self.conn.execute(
            "INSERT INTO books (library_id, series_id, path, format, size, mtime, title,
                series_index, volume, chapter, description, language, publisher,
                published_at, page_count, cover_path, epub_version)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
             ON CONFLICT (path) DO UPDATE SET
                library_id = excluded.library_id, series_id = excluded.series_id,
                format = excluded.format, size = excluded.size, mtime = excluded.mtime,
                title = excluded.title, series_index = excluded.series_index,
                volume = excluded.volume, chapter = excluded.chapter,
                description = excluded.description, language = excluded.language,
                publisher = excluded.publisher, published_at = excluded.published_at,
                page_count = excluded.page_count, cover_path = excluded.cover_path,
                epub_version = excluded.epub_version,
                updated_at = unixepoch()",
            params![
                b.library_id,
                series_id,
                path,
                format.as_str(),
                b.size,
                b.mtime,
                b.title,
                series_index.map(f64::from),
                m.volume.map(f64::from),
                m.chapter.map(f64::from),
                m.description,
                m.language,
                m.publisher,
                m.published_at,
                m.page_count,
                cover,
                m.epub_version,
            ],
        )?;
        let id = match existing {
            Some((id, _)) => id,
            None => self.conn.last_insert_rowid(),
        };
        self.set_authors(id, &m.authors)?;
        self.reindex(id)?;
        Ok(id)
    }

    // ---- reading ---------------------------------------------------------

    pub fn book(&self, id: Id) -> Result<Book> {
        let sql = format!(
            "SELECT {BOOK_COLUMNS} FROM books b LEFT JOIN series s ON s.id = b.series_id WHERE b.id = ?1"
        );
        self.conn
            .query_row(&sql, [id], book_from_row)
            .optional()?
            .ok_or(Error::NotFound)
    }

    pub fn books(&self, q: &BookQuery) -> Result<Vec<Book>> {
        let mut sql = format!(
            "SELECT {BOOK_COLUMNS} FROM books b LEFT JOIN series s ON s.id = b.series_id WHERE 1"
        );
        let mut args: Vec<Value> = Vec::new();
        if let Some((cond, v)) = q.scope.condition("b.library_id") {
            sql.push_str(&format!(" AND {cond}"));
            args.extend(v);
        }
        if let Some(id) = q.series_id {
            sql.push_str(" AND b.series_id = ?");
            args.push(id.into());
        }
        if q.no_series {
            sql.push_str(" AND b.series_id IS NULL");
        }
        if let Some(author) = &q.author {
            sql.push_str(
                " AND b.id IN (SELECT ba.book_id FROM book_authors ba
                   JOIN authors a ON a.id = ba.author_id WHERE a.name = ?)",
            );
            args.push(author.clone().into());
        }
        if let Some(fts) = q.search.as_deref().and_then(fts_query) {
            sql.push_str(" AND b.id IN (SELECT rowid FROM books_fts WHERE books_fts MATCH ?)");
            args.push(fts.into());
        }
        sql.push_str(" ORDER BY ");
        sql.push_str(match q.sort {
            SortBy::Title if q.series_id.is_some() => SERIES_ORDER,
            SortBy::Title => "b.title COLLATE natsort",
            SortBy::RecentlyAdded => "b.added_at DESC, b.id DESC",
            SortBy::Author => {
                "(SELECT a.sort_name FROM book_authors ba JOIN authors a ON a.id = ba.author_id
                  WHERE ba.book_id = b.id ORDER BY ba.position LIMIT 1) IS NULL,
                 (SELECT a.sort_name FROM book_authors ba JOIN authors a ON a.id = ba.author_id
                  WHERE ba.book_id = b.id ORDER BY ba.position LIMIT 1) COLLATE natsort,
                 b.title COLLATE natsort"
            }
        });
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(args), book_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn series_sql() -> String {
        format!(
            "SELECT s.id, s.library_id, s.name, s.description, s.locked,
                (SELECT b.cover_path FROM books b WHERE b.series_id = s.id
                   AND b.cover_path IS NOT NULL ORDER BY {SERIES_ORDER} LIMIT 1),
                (SELECT count(*) FROM books b WHERE b.series_id = s.id),
                (SELECT count(*) FROM books b WHERE b.series_id = s.id AND b.read_status = 'read'),
                (SELECT count(*) FROM books b WHERE b.series_id = s.id AND b.format = 'epub'
                   AND b.epub_version NOT LIKE '3%'),
                (SELECT count(*) FROM books b WHERE b.series_id = s.id AND b.format = 'cbr'),
                (SELECT group_concat(name, char(31)) FROM (
                   SELECT a.name FROM books b
                   JOIN book_authors ba ON ba.book_id = b.id
                   JOIN authors a ON a.id = ba.author_id
                   WHERE b.series_id = s.id GROUP BY a.id
                   ORDER BY count(*) DESC, min(ba.position), a.sort_name COLLATE natsort))
             FROM series s"
        )
    }

    pub fn series(&self, id: Id) -> Result<Series> {
        let sql = format!("{} WHERE s.id = ?1", Self::series_sql());
        self.conn
            .query_row(&sql, [id], series_from_row)
            .optional()?
            .ok_or(Error::NotFound)
    }

    pub fn series_list(
        &self,
        scope: Scope,
        search: Option<&str>,
        sort: SortBy,
    ) -> Result<Vec<Series>> {
        let mut sql = format!("{} WHERE 1", Self::series_sql());
        let mut args: Vec<Value> = Vec::new();
        if let Some((cond, v)) = scope.condition("s.library_id") {
            sql.push_str(&format!(" AND {cond}"));
            args.extend(v);
        }
        if let Some(fts) = search.and_then(fts_query) {
            sql.push_str(
                " AND s.id IN (SELECT series_id FROM books WHERE id IN
                    (SELECT rowid FROM books_fts WHERE books_fts MATCH ?))",
            );
            args.push(fts.into());
        }
        sql.push_str(match sort {
            SortBy::RecentlyAdded => {
                " ORDER BY (SELECT max(added_at) FROM books b WHERE b.series_id = s.id) DESC, s.id DESC"
            }
            SortBy::Title | SortBy::Author => " ORDER BY s.sort_name COLLATE natsort",
        });
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(args), series_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Authors with their book count.
    pub fn authors(&self, scope: Scope) -> Result<Vec<(String, i64)>> {
        let mut sql = String::from(
            "SELECT a.name, count(*) FROM authors a
             JOIN book_authors ba ON ba.author_id = a.id
             JOIN books b ON b.id = ba.book_id WHERE 1",
        );
        let mut args: Vec<Value> = Vec::new();
        if let Some((cond, v)) = scope.condition("b.library_id") {
            sql.push_str(&format!(" AND {cond}"));
            args.extend(v);
        }
        sql.push_str(" GROUP BY a.id ORDER BY a.sort_name COLLATE natsort");
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(args), |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Number of books in a scope.
    pub fn book_count(&self, scope: Scope) -> Result<i64> {
        let mut sql = String::from("SELECT count(*) FROM books b WHERE 1");
        let mut args: Vec<Value> = Vec::new();
        if let Some((cond, v)) = scope.condition("b.library_id") {
            sql.push_str(&format!(" AND {cond}"));
            args.extend(v);
        }
        Ok(self
            .conn
            .query_row(&sql, params_from_iter(args), |r| r.get(0))?)
    }

    /// Up to `limit` cover paths of the books in a scope, for the home piles.
    /// A series contributes a single cover (its first volume), so the pile does
    /// not show the same series several times. Most recently added first.
    pub fn sample_covers(&self, scope: Scope, limit: usize) -> Result<Vec<PathBuf>> {
        // A standalone book is a group of its own.
        let group = "b.series_id, CASE WHEN b.series_id IS NULL THEN b.id END";
        let mut sql = format!(
            "SELECT cover_path FROM (
               SELECT b.cover_path,
                 row_number() OVER (PARTITION BY {group} ORDER BY {SERIES_ORDER}) AS rank,
                 max(b.added_at) OVER (PARTITION BY {group}) AS recent,
                 max(b.id) OVER (PARTITION BY {group}) AS latest
               FROM books b WHERE b.cover_path IS NOT NULL"
        );
        let mut args: Vec<Value> = Vec::new();
        if let Some((cond, v)) = scope.condition("b.library_id") {
            sql.push_str(&format!(" AND {cond}"));
            args.extend(v);
        }
        sql.push_str(") WHERE rank = 1 ORDER BY recent DESC, latest DESC LIMIT ?");
        args.push((limit as i64).into());
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(args), |r| r.get::<_, String>(0))?;
        Ok(rows
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .map(PathBuf::from)
            .collect())
    }

    /// Up to `limit` books of a library, each from a different series (a
    /// standalone book is a series of its own), most recently added first.
    pub fn sample_books(&self, library_id: Id, limit: usize) -> Result<Vec<Book>> {
        let group = "b.series_id, CASE WHEN b.series_id IS NULL THEN b.id END";
        let sql = format!(
            "SELECT * FROM (
               SELECT {BOOK_COLUMNS},
                 row_number() OVER (PARTITION BY {group} ORDER BY {SERIES_ORDER}) AS rank,
                 max(b.added_at) OVER (PARTITION BY {group}) AS recent,
                 max(b.id) OVER (PARTITION BY {group}) AS latest
               FROM books b LEFT JOIN series s ON s.id = b.series_id
               WHERE b.library_id = ?1
             ) WHERE rank = 1 ORDER BY recent DESC, latest DESC LIMIT ?2"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params![library_id, limit as i64], book_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Up to `limit` cover paths of the books of a series, in reading order.
    pub fn series_covers(&self, series_id: Id, limit: usize) -> Result<Vec<PathBuf>> {
        let sql = format!(
            "SELECT b.cover_path FROM books b WHERE b.series_id = ?1
               AND b.cover_path IS NOT NULL ORDER BY {SERIES_ORDER} LIMIT ?2"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params![series_id, limit as i64], |r| r.get::<_, String>(0))?;
        Ok(rows
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .map(PathBuf::from)
            .collect())
    }

    /// File of the first volume of a series, in reading order.
    pub fn series_first_book(&self, series_id: Id) -> Result<Option<PathBuf>> {
        let sql = format!(
            "SELECT b.path FROM books b WHERE b.series_id = ?1 ORDER BY {SERIES_ORDER} LIMIT 1"
        );
        Ok(self
            .conn
            .query_row(&sql, params![series_id], |r| r.get::<_, String>(0))
            .optional()?
            .map(PathBuf::from))
    }

    /// Totals across all libraries: (series, books, authors).
    pub fn totals(&self) -> Result<(i64, i64, i64)> {
        Ok(self.conn.query_row(
            "SELECT (SELECT count(*) FROM series), (SELECT count(*) FROM books),
                    (SELECT count(DISTINCT author_id) FROM book_authors)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?)
    }

    // ---- user edits ------------------------------------------------------

    pub fn set_read_status(&self, book_id: Id, status: ReadStatus) -> Result<()> {
        self.conn.execute(
            "UPDATE books SET read_status = ?2 WHERE id = ?1",
            params![book_id, status.as_str()],
        )?;
        Ok(())
    }

    /// Remember where the built-in reader is in a book: `location` is an EPUB CFI,
    /// or a page index for comics and PDFs; `fraction` is the share read.
    pub fn set_reading_position(&self, book_id: Id, location: &str, fraction: f64) -> Result<()> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        self.set_reading_position_at(book_id, location, fraction, now)
    }

    /// Like `set_reading_position`, for a position reached at `at` (seconds since
    /// the epoch), e.g. on an e-reader.
    pub fn set_reading_position_at(
        &self,
        book_id: Id,
        location: &str,
        fraction: f64,
        at: i64,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO reading_positions (book_id, location, fraction, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (book_id) DO UPDATE SET
                location = excluded.location, fraction = excluded.fraction,
                updated_at = excluded.updated_at",
            params![book_id, location, fraction.clamp(0.0, 1.0), at],
        )?;
        Ok(())
    }

    /// When the reading position of a book was last saved (seconds since the epoch).
    pub fn reading_position_updated_at(&self, book_id: Id) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT updated_at FROM reading_positions WHERE book_id = ?1",
                [book_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Where the built-in reader left a book, if it was ever opened there.
    pub fn reading_position(&self, book_id: Id) -> Result<Option<(String, f64)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT location, fraction FROM reading_positions WHERE book_id = ?1",
                [book_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    pub fn set_series_read_status(&self, series_id: Id, status: ReadStatus) -> Result<()> {
        self.conn.execute(
            "UPDATE books SET read_status = ?2 WHERE series_id = ?1",
            params![series_id, status.as_str()],
        )?;
        Ok(())
    }

    /// Save user edited metadata and lock it against rescans.
    pub fn edit_book(&self, id: Id, edit: &BookEdit) -> Result<()> {
        self.transaction(|db| {
            let library_id: Id = db
                .conn
                .query_row("SELECT library_id FROM books WHERE id = ?1", [id], |r| {
                    r.get(0)
                })
                .optional()?
                .ok_or(Error::NotFound)?;
            let series_id = match edit.series.as_deref().map(str::trim) {
                Some(name) if !name.is_empty() => db.series_id_for(library_id, name)?,
                _ => None,
            };
            db.conn.execute(
                "UPDATE books SET title = ?2, series_id = ?3, series_index = ?4,
                    description = ?5, language = ?6, publisher = ?7, published_at = ?8,
                    meta_locked = 1, updated_at = unixepoch()
                 WHERE id = ?1",
                params![
                    id,
                    edit.title.trim(),
                    series_id,
                    edit.series_index.map(f64::from),
                    edit.description.as_deref().filter(|d| !d.trim().is_empty()),
                    edit.language.as_deref().filter(|d| !d.trim().is_empty()),
                    edit.publisher.as_deref().filter(|d| !d.trim().is_empty()),
                    edit.published_at
                        .as_deref()
                        .filter(|d| !d.trim().is_empty())
                ],
            )?;
            db.set_authors(id, &edit.authors)?;
            db.reindex(id)?;
            db.prune()
        })
    }

    /// Record the file's new size / mtime after we rewrote it ourselves, so the
    /// next scan does not see it as changed.
    pub fn refresh_file_state(&self, id: Id, mtime: i64, size: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE books SET mtime = ?2, size = ?3 WHERE id = ?1",
            params![id, mtime, size],
        )?;
        Ok(())
    }

    pub fn set_cover_path(&self, id: Id, cover: &Path) -> Result<()> {
        self.conn.execute(
            "UPDATE books SET cover_path = ?2 WHERE id = ?1",
            params![id, path_to_sql(cover)],
        )?;
        Ok(())
    }

    /// Point a book at a new file (after we converted it), keeping its id so
    /// read status and edits survive.
    pub fn set_book_file(
        &self,
        id: Id,
        path: &Path,
        format: Format,
        mtime: i64,
        size: i64,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE books SET path = ?2, format = ?3, mtime = ?4, size = ?5 WHERE id = ?1",
            params![id, path_to_sql(path), format.as_str(), mtime, size],
        )?;
        Ok(())
    }

    /// Record the EPUB version after we upgraded the file ourselves.
    pub fn set_epub_version(&self, id: Id, version: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE books SET epub_version = ?2 WHERE id = ?1",
            params![id, version],
        )?;
        Ok(())
    }

    /// Rename / describe a series and lock it.
    pub fn edit_series(&self, id: Id, name: &str, description: Option<&str>) -> Result<()> {
        self.transaction(|db| {
            db.conn.execute(
                "UPDATE series SET name = ?2, description = ?3, locked = 1 WHERE id = ?1",
                params![
                    id,
                    name.trim(),
                    description.filter(|d| !d.trim().is_empty())
                ],
            )?;
            let ids: Vec<Id> = {
                let mut st = db
                    .conn
                    .prepare("SELECT id FROM books WHERE series_id = ?1")?;
                st.query_map([id], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?
            };
            for book in ids {
                db.reindex(book)?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db_with_lib(kind: LibraryKind) -> (Db, Id) {
        let db = Db::open_in_memory().unwrap();
        let id = db.add_library("Lib", Path::new("/lib"), kind).unwrap();
        (db, id)
    }

    fn new_book(
        lib: Id,
        path: &str,
        title: &str,
        series: Option<&str>,
        vol: Option<f32>,
    ) -> NewBook {
        NewBook {
            library_id: lib,
            path: PathBuf::from(path),
            size: 10,
            mtime: 1,
            title: title.into(),
            series: series.map(Into::into),
            meta: BookMeta {
                volume: vol,
                authors: vec!["Eiichiro Oda".into()],
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn epub_version_is_tracked() {
        let (db, lib) = db_with_lib(LibraryKind::Books);
        let mut v2 = new_book(lib, "/a.epub", "A", Some("S"), None);
        v2.meta.epub_version = Some("2.0".into());
        let mut v3 = new_book(lib, "/b.epub", "B", Some("S"), None);
        v3.meta.epub_version = Some("3.0".into());
        let id2 = db.upsert_book(&v2).unwrap();
        let id3 = db.upsert_book(&v3).unwrap();
        let sid = db.book(id2).unwrap().series_id.unwrap();

        assert!(db.book(id2).unwrap().epub_upgradable());
        assert!(!db.book(id3).unwrap().epub_upgradable());
        assert_eq!(db.series(sid).unwrap().upgradable_count, 1);

        db.set_epub_version(id2, "3.0").unwrap();
        assert!(!db.book(id2).unwrap().epub_upgradable());
        assert_eq!(db.series(sid).unwrap().upgradable_count, 0);
    }

    #[test]
    fn epubs_without_known_version_are_rescanned() {
        let (db, lib) = db_with_lib(LibraryKind::Books);
        let mut b = new_book(lib, "/a.epub", "A", None, None);
        b.format = Some(Format::Epub);
        db.upsert_book(&b).unwrap();
        assert_eq!(db.file_states(lib).unwrap()[Path::new("/a.epub")].0, -1);
        b.meta.epub_version = Some("2.0".into());
        db.upsert_book(&b).unwrap();
        assert_eq!(db.file_states(lib).unwrap()[Path::new("/a.epub")].0, 1);
    }

    #[test]
    fn standalone_books_and_sample_covers() {
        let (db, lib) = db_with_lib(LibraryKind::Books);
        let mut a = new_book(lib, "/lib/a.epub", "A", Some("S"), None);
        a.cover_path = Some(PathBuf::from("/c/a.jpg"));
        db.upsert_book(&a).unwrap();
        db.upsert_book(&new_book(lib, "/lib/b.epub", "B", None, None))
            .unwrap();
        let alone = db
            .books(&BookQuery {
                no_series: true,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(alone.len(), 1);
        assert_eq!(alone[0].title, "B");
        let covers = db
            .sample_covers(Scope::Kind(LibraryKind::Books), 3)
            .unwrap();
        assert_eq!(covers, vec![PathBuf::from("/c/a.jpg")]);
        assert!(
            db.sample_covers(Scope::Kind(LibraryKind::Manga), 3)
                .unwrap()
                .is_empty()
        );
        let series = db.series_list(Scope::All, None, SortBy::Title).unwrap();
        assert_eq!(db.series_covers(series[0].id, 3).unwrap().len(), 1);
    }

    #[test]
    fn sample_covers_take_one_cover_per_series() {
        let (db, lib) = db_with_lib(LibraryKind::Books);
        let add = |path: &str, series: Option<&str>, vol: Option<f32>| {
            let mut b = new_book(lib, &format!("{path}.epub"), path, series, vol);
            b.cover_path = Some(PathBuf::from(format!("{path}.jpg")));
            db.upsert_book(&b).unwrap();
        };
        add("/s2", Some("S"), Some(2.0));
        add("/s1", Some("S"), Some(1.0));
        add("/alone", None, None);
        add("/s3", Some("S"), Some(3.0));
        add("/t1", Some("T"), Some(1.0));
        let covers = db.sample_covers(Scope::All, 5).unwrap();
        assert_eq!(
            covers,
            ["/t1.jpg", "/s1.jpg", "/alone.jpg"].map(PathBuf::from)
        );
        let books = db.sample_books(lib, 2).unwrap();
        let paths: Vec<_> = books.iter().map(|b| b.path.clone()).collect();
        assert_eq!(paths, ["/t1.epub", "/s1.epub"].map(PathBuf::from));
        assert_eq!(books[1].series_name.as_deref(), Some("S"));
        let series = db.series_list(Scope::All, None, SortBy::Title).unwrap();
        let s = series.iter().find(|s| s.name == "S").unwrap();
        assert_eq!(
            db.series_first_book(s.id).unwrap(),
            Some(PathBuf::from("/s1.epub"))
        );
    }

    #[test]
    fn libraries_crud() {
        let (db, id) = db_with_lib(LibraryKind::Manga);
        let libs = db.libraries().unwrap();
        assert_eq!(libs.len(), 1);
        assert_eq!(libs[0].kind, LibraryKind::Manga);
        assert_eq!(libs[0].root_path, PathBuf::from("/lib"));
        db.remove_library(id).unwrap();
        assert!(db.libraries().unwrap().is_empty());
    }

    #[test]
    fn hidden_libraries_are_left_out_of_combined_scopes() {
        let (db, mine) = db_with_lib(LibraryKind::Comics);
        let kids = db
            .add_library("Kids", Path::new("/kids"), LibraryKind::Comics)
            .unwrap();
        db.upsert_book(&new_book(mine, "/lib/a.cbz", "Mine", Some("M"), Some(1.0)))
            .unwrap();
        db.upsert_book(&new_book(
            kids,
            "/kids/b.cbz",
            "Theirs",
            Some("K"),
            Some(1.0),
        ))
        .unwrap();
        db.set_library_hidden(kids, true).unwrap();
        assert!(db.library(kids).unwrap().hidden);

        let titles = |scope| -> Vec<String> {
            db.books(&BookQuery {
                scope,
                ..Default::default()
            })
            .unwrap()
            .into_iter()
            .map(|b| b.title)
            .collect()
        };
        assert_eq!(titles(Scope::Shown), ["Mine"]);
        assert_eq!(titles(Scope::Kind(LibraryKind::Comics)), ["Mine"]);
        assert_eq!(titles(Scope::Library(kids)), ["Theirs"]);
        assert_eq!(titles(Scope::All), ["Mine", "Theirs"]);
        assert_eq!(db.book_count(Scope::Kind(LibraryKind::Comics)).unwrap(), 1);
        let series = db.series_list(Scope::Shown, None, SortBy::Title).unwrap();
        assert_eq!(series.len(), 1);
        assert_eq!(
            db.authors(Scope::Shown).unwrap(),
            [("Eiichiro Oda".to_owned(), 1)]
        );

        db.set_library_hidden(kids, false).unwrap();
        assert_eq!(titles(Scope::Shown), ["Mine", "Theirs"]);
    }

    #[test]
    fn books_are_grouped_in_series_and_sorted_by_volume() {
        let (db, lib) = db_with_lib(LibraryKind::Manga);
        db.upsert_book(&new_book(
            lib,
            "/lib/op/v10.cbz",
            "One Piece v10",
            Some("One Piece"),
            Some(10.0),
        ))
        .unwrap();
        db.upsert_book(&new_book(
            lib,
            "/lib/op/v2.cbz",
            "One Piece v2",
            Some("one piece"),
            Some(2.0),
        ))
        .unwrap();
        db.upsert_book(&new_book(lib, "/lib/x.cbz", "Standalone", None, None))
            .unwrap();

        let series = db
            .series_list(Scope::Library(lib), None, SortBy::Title)
            .unwrap();
        assert_eq!(series.len(), 1);
        assert_eq!(series[0].name, "One Piece");
        assert_eq!(series[0].book_count, 2);

        let books = db
            .books(&BookQuery {
                series_id: Some(series[0].id),
                ..Default::default()
            })
            .unwrap();
        let titles: Vec<_> = books.iter().map(|b| b.title.as_str()).collect();
        assert_eq!(titles, ["One Piece v2", "One Piece v10"]);
        assert_eq!(books[0].authors, ["Eiichiro Oda"]);
        assert_eq!(books[0].format, Format::Cbz);
    }

    #[test]
    fn natural_title_sort() {
        let (db, lib) = db_with_lib(LibraryKind::Books);
        for t in ["Book 10", "Book 2", "book 1"] {
            db.upsert_book(&new_book(lib, &format!("/lib/{t}.epub"), t, None, None))
                .unwrap();
        }
        let books = db.books(&BookQuery::default()).unwrap();
        let titles: Vec<_> = books.iter().map(|b| b.title.as_str()).collect();
        assert_eq!(titles, ["book 1", "Book 2", "Book 10"]);
    }

    #[test]
    fn upsert_updates_existing_path() {
        let (db, lib) = db_with_lib(LibraryKind::Books);
        let id1 = db
            .upsert_book(&new_book(lib, "/lib/a.epub", "Old", None, None))
            .unwrap();
        db.set_read_status(id1, ReadStatus::Read).unwrap();
        let id2 = db
            .upsert_book(&new_book(lib, "/lib/a.epub", "New", None, None))
            .unwrap();
        assert_eq!(id1, id2);
        let b = db.book(id1).unwrap();
        assert_eq!(b.title, "New");
        assert_eq!(b.read_status, ReadStatus::Read, "rescan keeps read status");
    }

    #[test]
    fn reading_position_survives_rescan_and_follows_deletion() {
        let (db, lib) = db_with_lib(LibraryKind::Books);
        let id = db
            .upsert_book(&new_book(lib, "/lib/a.epub", "A", None, None))
            .unwrap();
        assert_eq!(db.reading_position(id).unwrap(), None);
        db.set_reading_position(id, "epubcfi(/6/4!/4/2)", 0.1)
            .unwrap();
        db.set_reading_position(id, "epubcfi(/6/8!/4/2)", 0.4)
            .unwrap();
        db.upsert_book(&new_book(lib, "/lib/a.epub", "A", None, None))
            .unwrap();
        assert_eq!(
            db.reading_position(id).unwrap(),
            Some(("epubcfi(/6/8!/4/2)".to_owned(), 0.4))
        );
        assert_eq!(db.book(id).unwrap().progress, Some(0.4));
        db.delete_book_by_path(Path::new("/lib/a.epub")).unwrap();
        assert_eq!(db.reading_position(id).unwrap(), None);
    }

    #[test]
    fn edited_books_are_locked_against_rescan() {
        let (db, lib) = db_with_lib(LibraryKind::Books);
        let id = db
            .upsert_book(&new_book(lib, "/lib/a.epub", "Scanned", None, None))
            .unwrap();
        db.edit_book(
            id,
            &BookEdit {
                title: "Edited".into(),
                authors: vec!["Me".into()],
                series: Some("My Series".into()),
                series_index: Some(3.0),
                ..Default::default()
            },
        )
        .unwrap();
        let mut rescan = new_book(lib, "/lib/a.epub", "Scanned", None, None);
        rescan.size = 42;
        db.upsert_book(&rescan).unwrap();
        let b = db.book(id).unwrap();
        assert_eq!(b.title, "Edited");
        assert_eq!(b.authors, ["Me"]);
        assert_eq!(b.series_name.as_deref(), Some("My Series"));
        assert_eq!(b.size, 42);
        assert!(b.meta_locked);
    }

    #[test]
    fn full_text_search_on_title_author_series() {
        let (db, lib) = db_with_lib(LibraryKind::Manga);
        db.upsert_book(&new_book(
            lib,
            "/lib/1.cbz",
            "Romance Dawn",
            Some("One Piece"),
            Some(1.0),
        ))
        .unwrap();
        let mut other = new_book(lib, "/lib/2.cbz", "Naruto 1", Some("Naruto"), Some(1.0));
        other.meta.authors = vec!["Masashi Kishimoto".into()];
        db.upsert_book(&other).unwrap();

        let search = |s: &str| {
            db.books(&BookQuery {
                search: Some(s.into()),
                ..Default::default()
            })
            .unwrap()
            .into_iter()
            .map(|b| b.title)
            .collect::<Vec<_>>()
        };
        assert_eq!(search("piece"), ["Romance Dawn"]);
        assert_eq!(search("kishi"), ["Naruto 1"]);
        assert_eq!(search("dawn rom"), ["Romance Dawn"]);
        assert!(search("zzz").is_empty());
        assert_eq!(search("\"*(").len(), 2, "garbage input means no filter");

        let series = db
            .series_list(Scope::All, Some("oda"), SortBy::Title)
            .unwrap();
        assert_eq!(series.len(), 1);
        assert_eq!(series[0].name, "One Piece");
    }

    #[test]
    fn prune_removes_empty_series_and_authors() {
        let (db, lib) = db_with_lib(LibraryKind::Manga);
        db.upsert_book(&new_book(lib, "/lib/1.cbz", "A", Some("S"), None))
            .unwrap();
        db.delete_book_by_path(Path::new("/lib/1.cbz")).unwrap();
        db.prune().unwrap();
        assert!(
            db.series_list(Scope::All, None, SortBy::Title)
                .unwrap()
                .is_empty()
        );
        assert!(db.authors(Scope::All).unwrap().is_empty());
        assert!(
            db.books(&BookQuery {
                search: Some("A".into()),
                ..Default::default()
            })
            .unwrap()
            .is_empty()
        );
    }

    #[test]
    fn series_read_progress() {
        let (db, lib) = db_with_lib(LibraryKind::Manga);
        let a = db
            .upsert_book(&new_book(lib, "/lib/1.cbz", "A", Some("S"), Some(1.0)))
            .unwrap();
        db.upsert_book(&new_book(lib, "/lib/2.cbz", "B", Some("S"), Some(2.0)))
            .unwrap();
        db.set_read_status(a, ReadStatus::Read).unwrap();
        let s = &db.series_list(Scope::All, None, SortBy::Title).unwrap()[0];
        assert_eq!((s.read_count, s.book_count), (1, 2));
        db.set_series_read_status(s.id, ReadStatus::Read).unwrap();
        assert_eq!(db.series(s.id).unwrap().read_count, 2);
    }

    #[test]
    fn series_authors_most_frequent_first() {
        let (db, lib) = db_with_lib(LibraryKind::Manga);
        for (i, authors) in [&["Yamamoto"][..], &["Kakizaki", "Yamamoto"], &[]]
            .iter()
            .enumerate()
        {
            let mut b = new_book(lib, &format!("/lib/{i}.cbz"), "V", Some("Ichi"), None);
            b.meta.authors = authors.iter().map(|a| a.to_string()).collect();
            db.upsert_book(&b).unwrap();
        }
        let s = &db.series_list(Scope::All, None, SortBy::Title).unwrap()[0];
        assert_eq!(s.authors, ["Yamamoto", "Kakizaki"]);
        assert_eq!(db.series(s.id).unwrap().authors, s.authors);
    }

    #[test]
    fn authors_listing() {
        let (db, lib) = db_with_lib(LibraryKind::Books);
        db.upsert_book(&new_book(lib, "/lib/1.epub", "A", None, None))
            .unwrap();
        db.upsert_book(&new_book(lib, "/lib/2.epub", "B", None, None))
            .unwrap();
        assert_eq!(
            db.authors(Scope::Library(lib)).unwrap(),
            [("Eiichiro Oda".to_string(), 2)]
        );
        let by_author = db
            .books(&BookQuery {
                author: Some("Eiichiro Oda".into()),
                sort: SortBy::Author,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(by_author.len(), 2);
    }
}
