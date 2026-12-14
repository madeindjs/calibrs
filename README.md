# calibrs

A local library manager for ebooks, comics and manga, written in Rust:
the library management of Calibre with a cover-first interface inspired by Kavita.

- **Cover grid**: series and books shown with their covers, with an adjustable card size.
- **Series**: comics and manga are grouped by folder, `ComicInfo.xml` or file name
  (`One Piece v012 c1050.cbz`). EPUB series come from Calibre / EPUB3 metadata.
- **Formats**: EPUB, CBZ, CBR, PDF.
- **No built-in reader**: books open in the system default application, or in a
  command you configure per format.
- **Files stay where they are**: you add library folders and calibrs indexes them.
  Metadata lives in a local SQLite database; manual edits survive rescans.
- **Batch metadata editor**: the *Edit → Metadata table* sidebar entry lists books as editable rows (title,
  authors, series, index; click a column header to sort). Edit cells or set a series/author on the selected rows,
  then *Save*: for EPUBs the changes are written into the file's OPF (atomically,
  everything else in the archive is left untouched). Other formats are only
  stored in the database.
- **Automatic rescans** when files change (can be turned off).

## Usage

```sh
cargo run --release --bin calibrs
```

Then open **Settings → Add a library**, pick a folder and choose its type:

| Type   | Grouping                                                             |
|--------|----------------------------------------------------------------------|
| Books  | series from the EPUB metadata, or explicit `Tome 2` / `Vol. 2` names |
| Comics | one folder = one series                                              |
| Manga  | one folder = one series                                              |

### Try it with a demo library

```sh
CALIBRS_HOME=/tmp/calibrs-demo cargo run -p calibrs-core --example demo_library
CALIBRS_HOME=/tmp/calibrs-demo cargo run --bin calibrs
```

## Files

| What             | Linux default                       |
|------------------|-------------------------------------|
| Database         | `~/.local/share/calibrs/library.db` |
| Cover thumbnails | `~/.cache/calibrs/covers/`          |
| Configuration    | `~/.config/calibrs/config.toml`     |

Set `CALIBRS_HOME` to keep everything in a single folder.

```toml
# config.toml
card_width = 170.0
watch = true

[readers]
cbz = "mcomix {}"
epub = "foliate"
```

## Development

```sh
cargo test
cargo clippy --all-targets
```

The workspace has two crates:

- `crates/calibrs-core`: database, scanner, metadata extractors, launcher. No GUI dependencies.
- `crates/calibrs-gui`: the [iced](https://iced.rs) application.

CBR support uses the `unrar` crate, which bundles the (non-free) unrar C++ library.
Build without it with `cargo build --no-default-features -p calibrs-core`.
