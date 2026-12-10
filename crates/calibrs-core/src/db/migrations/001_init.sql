CREATE TABLE libraries (
    id           INTEGER PRIMARY KEY,
    name         TEXT NOT NULL,
    root_path    TEXT NOT NULL UNIQUE,
    kind         TEXT NOT NULL CHECK (kind IN ('books', 'comics', 'manga')),
    created_at   INTEGER NOT NULL DEFAULT (unixepoch()),
    last_scan_at INTEGER
);

CREATE TABLE series (
    id          INTEGER PRIMARY KEY,
    library_id  INTEGER NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    sort_name   TEXT NOT NULL,
    description TEXT,
    locked      INTEGER NOT NULL DEFAULT 0,
    UNIQUE (library_id, sort_name)
);

CREATE TABLE books (
    id           INTEGER PRIMARY KEY,
    library_id   INTEGER NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    series_id    INTEGER REFERENCES series(id) ON DELETE SET NULL,
    path         TEXT NOT NULL UNIQUE,
    format       TEXT NOT NULL,
    size         INTEGER NOT NULL,
    mtime        INTEGER NOT NULL,
    title        TEXT NOT NULL,
    series_index REAL,
    volume       REAL,
    chapter      REAL,
    description  TEXT,
    language     TEXT,
    publisher    TEXT,
    published_at TEXT,
    page_count   INTEGER,
    cover_path   TEXT,
    read_status  TEXT NOT NULL DEFAULT 'unread',
    added_at     INTEGER NOT NULL DEFAULT (unixepoch()),
    updated_at   INTEGER NOT NULL DEFAULT (unixepoch()),
    meta_locked  INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX books_library ON books(library_id);
CREATE INDEX books_series ON books(series_id);

CREATE TABLE authors (
    id        INTEGER PRIMARY KEY,
    name      TEXT NOT NULL UNIQUE,
    sort_name TEXT NOT NULL
);

CREATE TABLE book_authors (
    book_id   INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    author_id INTEGER NOT NULL REFERENCES authors(id) ON DELETE CASCADE,
    position  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (book_id, author_id)
);

CREATE TABLE tags (
    id   INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE
);

CREATE TABLE book_tags (
    book_id INTEGER NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    tag_id  INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY (book_id, tag_id)
);

-- Full text index, rowid = books.id, maintained by the repository.
CREATE VIRTUAL TABLE books_fts USING fts5(title, authors, series, tokenize = 'unicode61 remove_diacritics 2');
CREATE TRIGGER books_fts_delete AFTER DELETE ON books BEGIN
    DELETE FROM books_fts WHERE rowid = old.id;
END;
