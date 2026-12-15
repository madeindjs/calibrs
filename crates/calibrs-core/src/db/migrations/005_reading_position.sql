-- Where the built-in reader left each book: an EPUB CFI and the share read (0..1).
CREATE TABLE reading_positions (
    book_id    INTEGER PRIMARY KEY REFERENCES books(id) ON DELETE CASCADE,
    cfi        TEXT NOT NULL,
    fraction   REAL NOT NULL,
    updated_at INTEGER NOT NULL DEFAULT (unixepoch())
);
