-- Reading positions also cover comics and PDFs (a page index), not only EPUB CFIs.
ALTER TABLE reading_positions RENAME COLUMN cfi TO location;
