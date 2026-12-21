# calibrs

An alternative to [Calibre](https://calibre-ebook.com) for managing a library of
ebooks, comics and manga, written in Rust.

Website and downloads: <https://calibrs.rsseau.fr>

[![Quick tour of calibrs: the library home with books, comics and manga](website/public/media/quicktour-poster.webp)](website/public/media/quicktour.mp4)

*Click the image to watch the quick tour.*

## Why

Calibre keeps its own internal database and imposes its own folder structure:
without Calibre you can no longer browse or trust your files. calibrs takes the
opposite stance:

> **The files are the single source of truth.**

- Titles, authors, series, covers and other metadata are **written into the files
  themselves** (OPF for EPUB, `ComicInfo.xml` for CBZ, the Info dictionary for PDF).
  A CBR is converted to CBZ when its metadata is edited, so it can carry them too.
- Your folders stay readable and usable with any other tool. Files can be organized
  with a configurable path format (e.g. using the `{#}` series index placeholder).
- The SQLite database is **not** a library of record. It only stores the list of
  library folders (several can be added, e.g. one for books and one for comics or
  manga) plus a rebuildable cache (index, cover thumbnails). Delete it and a rescan
  gives back everything except your reading state (read status, where you stopped
  in a book), which is kept there only.

## Goals

- The metadata management of Calibre: browse, search, batch edit, organize.
- First-class **EPUB**, **CBZ**, **CBR** and **PDF**, with a focus on EPUB, comics and manga.
- Cover-first interface inspired by Kavita.
- Kobo integration with **on-the-fly conversion**: sending an EPUB converts it to
  KEPUB (with [kepubverto](https://github.com/veripublica/kepubverto)) on the
  device, so only one version of each book is ever stored. When sending CBZ and
  CBR comics, calibrs asks for the Kobo model (preselected from the connected
  device and remembered per device) or a custom screen size, and whether to keep
  the colours. Pages are fitted into that screen, in grayscale tuned for e-ink
  by [comically](https://github.com/nicoburniske/comically) or in colour for
  Kaleido screens, packaged as a fixed-layout EPUB, then converted the same way
  (right-to-left for manga libraries).

  A whole series can be sent at once (right-click it, or **Send to Kobo** on its
  page): only the books not yet on the Kobo are sent. A book already on the Kobo
  can be resent, for example after editing its metadata: the copy on the device
  is overwritten in place, so the Kobo keeps its reading progress.

  [![Sending a comic to a Kobo Libra 2](website/public/media/cbz-to-kobo-poster.webp)](website/public/media/cbz-to-kobo.mp4)

  *Sending a comic to a Kobo Libra 2 (click to watch).*

  With **Settings → Kobo → Sync reading progress**, connecting a Kobo imports
  what you read on it: books are marked as being read or read, and the built-in
  reader resumes at the chapter (EPUB) or page (comics) where you stopped on the
  Kobo, when that is more recent. The Kobo itself is not modified for this.

  The Kobo firmware ignores the series stored in sideloaded books. With
  **Settings → Kobo → Sync series** (off by default, as it updates the Kobo's
  database), connecting a Kobo reads the series from the files on the device and
  writes it into `.kobo/KoboReader.sqlite`, like calibre does. Books sent during a
  connection get theirs on the next one, once the Kobo has imported them. This is
  the only change calibrs makes to the Kobo's database.

Out of scope: calibrs is about **library management first**. Books can be read in
a simple built-in reader, or open in the system default application or a command
you configure per format. There is no built-in editor.

## Features

- **Cover grid**: series and books shown with their covers, with an adjustable card size.
- **Series**: comics and manga are grouped by folder, `ComicInfo.xml` or file name
  (`One Piece v012 c1050.cbz`). EPUB series come from Calibre / EPUB3 metadata.
- **Multiple libraries**, each with its own type and folder.
- **Hide a library**: right-click it (or use the toggles in *Settings* and in its
  settings) to keep it out of Home, the library types, the search and the metadata
  table, for example to keep the children's comics apart from yours. A hidden library
  is still scanned and synced with your devices.
- **Batch metadata editor**: the *⋮ → Edit metadata* menu entry lists the books
  of the current screen (everything from Home, one type, one series or one book) as
  editable rows (title, authors, series, index; click a column header to sort).
  Edit cells directly, then *Save*: changes are written into the files
  (atomic rewrite, everything else in the archive is left untouched).
- **File organization** per library with a path format.
- **Import files**: right-click a library (or *Import files…* in its settings) to
  copy books into its folder; they are scanned and organized with its path format.
- **Automatic rescans** when files change (can be turned off).
- **Built-in reader**: EPUBs are shown by
  [foliate-js](https://github.com/johnfactotum/foliate-js) in the system webview
  (WebKit on macOS and Linux, WebView2 on Windows); CBZ, CBR and PDF one page at a
  time, right to left in manga libraries. It resumes where you stopped and marks
  the book as read at the end. Turn pages with the arrow keys, Space, a click on
  either half of a comic page or the bottom bar; Esc goes back. *Settings → Readers*
  sends a format to an external application instead.

## Usage

Prebuilt binaries are on the [releases page](https://github.com/madeindjs/calibrs/releases).
To build from source you need a Rust toolchain and a C++ compiler (for the bundled
unrar library). On Linux, also install the GTK 3 and WebKitGTK 4.1 development
packages used by the reader's webview and the file dialogs. On Debian and Ubuntu:

```sh
sudo apt-get install build-essential pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev \
  libsoup-3.0-dev libjavascriptcoregtk-4.1-dev libxkbcommon-dev
```

Other distributions ship the same libraries under their own package names. Without
them the build stops with `The system library glib-2.0 required by crate glib-sys
was not found`. Then:

```sh
cargo run --release --bin calibrs
```

On Linux, calibrs adds itself to the application menu at startup (a `.desktop` entry
and its icon in `~/.local/share`), which GNOME and other Wayland desktops need to show
its logo. The entry keeps pointing to the first binary that wrote it until that
binary is removed.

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
page_background = "scrolling" # or "still", "off"

# Formats opened with [readers] / the system default instead of the built-in reader.
[reader_kinds]
pdf = "external"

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
- `crates/calibrs-gui`: the [iced](https://iced.rs) application. The EPUB reader
  page lives in `crates/calibrs-gui/assets/reader/`, with a vendored subset of
  foliate-js (MIT; see `VENDOR.md` there).

CBR support uses the `unrar` crate, which bundles the (non-free) unrar C++ library.
Build without it with `cargo build --no-default-features -p calibrs-core`.

## License

AGPL-3.0-only (see `LICENSE`), because of the kepubverto dependency.
