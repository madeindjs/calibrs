# AGENTS.md

## Purpose

calibrs is an alternative to Calibre for managing ebook, comic and manga libraries
(EPUB, CBZ, CBR, PDF). See `README.md` for user-facing documentation.

## Core principles

1. **Files are the single source of truth.** Metadata edits must be written into the
   file itself (EPUB OPF, CBZ `ComicInfo.xml`, PDF Info dictionary). Never make the
   database the only place where some piece of metadata lives. A CBR cannot be
   written to, so it is converted to CBZ on save.
2. **The database is disposable.** SQLite stores the library locations (several
   libraries, each with a type: books, comics, manga) and a cache (index, thumbnails).
   Deleting it and rescanning must restore everything. Do not add features that
   would break this. The only exception is reading state (read status, reading
   positions of the built-in reader): it is local to this machine and lost with the
   database.
3. **Writes are safe.** Rewrite to a temp copy, verify, then rename over the
   original. Leave unrelated content in the archive untouched. Refuse when unsafe
   (e.g. encrypted PDFs).
4. **Management first.** Books can be read in a built-in reader, or in external apps
   (chosen per format in Settings). EPUBs use foliate-js in the system webview via
   `iced_wry`; CBZ, CBR and PDF pages are decoded by `pages::PageSource` and drawn by
   iced. No built-in editor.
5. **Format-agnostic.** Don't store a duplicate per format variant. Sending to a Kobo
   converts on the fly (EPUB to KEPUB via `kepubverto`; CBZ/CBR to fixed-layout EPUB via
   `comically-core`, a git dependency, then KEPUB) instead of keeping both files.

## Layout

- `crates/calibrs-core`: database, scanner, metadata readers/writers, file
  organization, launcher. No GUI dependencies.
- `crates/calibrs-gui`: the [iced](https://iced.rs) application. `src/reader.rs` hosts
  the reader. For EPUB, `assets/reader/` (page, glue `index.js`, vendored foliate-js) is
  embedded and served with the book from a `calibrs://` custom protocol; for comics
  and PDFs it keeps the decoded pages around the current one.

## Commands

```sh
cargo test
cargo clippy --all-targets
cargo run --release --bin calibrs
```

CBR support uses `unrar` (non-free C++ library); build without it with
`cargo build --no-default-features -p calibrs-core`.
