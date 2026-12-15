use calibrs_core::Db;
use calibrs_core::db::BookQuery;
use calibrs_core::model::{BookEdit, Format, LibraryKind, SortBy};
use calibrs_core::scan::{FolderPreview, ScanEvent, preview_folder, scan_library};
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;
use zip::write::SimpleFileOptions;

fn png() -> Vec<u8> {
    let img = image::RgbImage::from_pixel(20, 30, image::Rgb([200, 0, 0]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn cbz(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    zip.start_file("001.png", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&png()).unwrap();
    zip.finish().unwrap();
}

struct Fixture {
    _dir: tempfile::TempDir,
    root: std::path::PathBuf,
    covers: std::path::PathBuf,
    db: Db,
    lib: calibrs_core::model::Library,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("manga");
    let covers = dir.path().join("covers");
    cbz(&root.join("One Piece/One Piece v02.cbz"));
    cbz(&root.join("One Piece/One Piece v10.cbz"));
    cbz(&root.join("One Piece/One Piece v01.cbz"));
    cbz(&root.join("Berserk/Berserk Volume 1.cbz"));
    std::fs::write(root.join("Berserk/readme.txt"), "ignored").unwrap();
    std::fs::write(root.join("Berserk/broken.cbz"), "not a zip").unwrap();
    let db = Db::open(&dir.path().join("lib.db")).unwrap();
    let id = db.add_library("Manga", &root, LibraryKind::Manga).unwrap();
    let lib = db.library(id).unwrap();
    Fixture {
        _dir: dir,
        root,
        covers,
        db,
        lib,
    }
}

#[test]
fn folder_preview_counts_files_and_extracts_a_few_covers() {
    let f = fixture();
    let preview = preview_folder(&f.root, &f.covers, 3);
    assert_eq!(preview.counts, [(Format::Cbz, 5)]);
    assert_eq!(preview.total(), 5);
    assert_eq!(preview.covers.len(), 3, "broken.cbz is skipped");
    assert!(preview.covers.iter().all(|c| c.is_file()));

    // The scan finds the same thumbnails.
    scan_library(&f.db, &f.lib, &f.covers, |_| {}).unwrap();
    let covers: Vec<_> =
        f.db.books(&BookQuery::default())
            .unwrap()
            .into_iter()
            .filter_map(|b| b.cover_path)
            .collect();
    assert!(preview.covers.iter().all(|c| covers.contains(c)));

    let empty = tempfile::tempdir().unwrap();
    assert_eq!(
        preview_folder(empty.path(), &f.covers, 3),
        FolderPreview::default()
    );
}

#[test]
fn first_scan_groups_series_with_covers() {
    let f = fixture();
    let events = Mutex::new(Vec::new());
    let summary =
        scan_library(&f.db, &f.lib, &f.covers, |e| events.lock().unwrap().push(e)).unwrap();

    assert_eq!(summary.added, 5);
    assert_eq!(
        summary.failed.len(),
        1,
        "broken.cbz is reported but still listed"
    );
    assert!(matches!(
        events.lock().unwrap().last(),
        Some(ScanEvent::Finished(_))
    ));

    let series =
        f.db.series_list(
            calibrs_core::model::Scope::Library(f.lib.id),
            None,
            SortBy::Title,
        )
        .unwrap();
    let names: Vec<_> = series.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Berserk", "One Piece"]);
    let op = &series[1];
    assert_eq!(op.book_count, 3);
    assert!(op.cover_path.as_ref().unwrap().exists());

    let vols: Vec<_> =
        f.db.books(&BookQuery {
            series_id: Some(op.id),
            ..Default::default()
        })
        .unwrap()
        .iter()
        .map(|b| b.volume)
        .collect();
    assert_eq!(vols, [Some(1.0), Some(2.0), Some(10.0)]);
    assert!(f.db.library(f.lib.id).unwrap().last_scan_at.is_some());
}

#[test]
fn rescan_is_incremental_and_keeps_user_edits() {
    let f = fixture();
    scan_library(&f.db, &f.lib, &f.covers, |_| {}).unwrap();

    let again = scan_library(&f.db, &f.lib, &f.covers, |_| {}).unwrap();
    assert_eq!((again.added, again.updated, again.removed), (0, 0, 0));

    let v1 =
        f.db.books(&BookQuery {
            search: Some("v01".into()),
            ..Default::default()
        })
        .unwrap();
    let v1 = &v1[0];
    f.db.edit_book(
        v1.id,
        &BookEdit {
            title: "Romance Dawn".into(),
            series: Some("One Piece".into()),
            series_index: Some(1.0),
            ..Default::default()
        },
    )
    .unwrap();

    std::fs::remove_file(f.root.join("One Piece/One Piece v10.cbz")).unwrap();
    std::fs::remove_dir_all(f.root.join("Berserk")).unwrap();
    cbz(&f.root.join("Naruto/Naruto v01.cbz"));
    // touch v01 so that it is rescanned
    std::thread::sleep(std::time::Duration::from_millis(1100));
    cbz(&f.root.join("One Piece/One Piece v01.cbz"));

    let s = scan_library(&f.db, &f.lib, &f.covers, |_| {}).unwrap();
    assert_eq!((s.added, s.updated, s.removed), (1, 1, 3));
    assert_eq!(f.db.book(v1.id).unwrap().title, "Romance Dawn");
    let names: Vec<_> =
        f.db.series_list(calibrs_core::model::Scope::All, None, SortBy::Title)
            .unwrap()
            .into_iter()
            .map(|s| s.name)
            .collect();
    assert_eq!(names, ["Naruto", "One Piece"], "empty series are pruned");
}

#[test]
fn offline_library_is_not_wiped() {
    let f = fixture();
    scan_library(&f.db, &f.lib, &f.covers, |_| {}).unwrap();
    std::fs::rename(&f.root, f.root.with_extension("moved")).unwrap();
    let s = scan_library(&f.db, &f.lib, &f.covers, |_| {}).unwrap();
    assert!(s.offline);
    assert_eq!(f.db.books(&BookQuery::default()).unwrap().len(), 5);
}

fn epub(path: &Path, title: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let container = r#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#;
    let opf = format!(
        r#"<package xmlns="http://www.idpf.org/2007/opf" version="2.0">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>{title}</dc:title><dc:creator>Someone</dc:creator>
  </metadata><manifest/></package>"#
    );
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (name, data) in [
        ("mimetype", "application/epub+zip"),
        ("META-INF/container.xml", container),
        ("content.opf", opf.as_str()),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn save_batch_writes_epubs_and_survives_failures() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("books");
    epub(&root.join("a.epub"), "Alpha");
    epub(&root.join("b.epub"), "Beta");
    let db = Db::open(&dir.path().join("lib.db")).unwrap();
    let id = db.add_library("Books", &root, LibraryKind::Books).unwrap();
    let lib = db.library(id).unwrap();
    let covers = dir.path().join("covers");
    scan_library(&db, &lib, &covers, |_| {}).unwrap();

    let books = db.books(&BookQuery::default()).unwrap();
    let (a, b) = (&books[0], &books[1]);
    // b disappears from disk: its save must fail without aborting a's.
    std::fs::remove_file(&b.path).unwrap();
    let edit = |t: &str| BookEdit {
        title: t.into(),
        authors: vec!["Author".into()],
        series: Some("Saga".into()),
        series_index: Some(1.0),
        ..Default::default()
    };
    let res = calibrs_core::edit::save_batch(&db, &[(a.id, edit("New A")), (b.id, edit("New B"))]);
    assert!(res[0].1.is_ok());
    assert!(res[1].1.is_err());

    let meta = calibrs_core::metadata::extract(&a.path).unwrap().meta;
    assert_eq!(meta.title.as_deref(), Some("New A"));
    assert_eq!(meta.series.as_deref(), Some("Saga"));
    assert_eq!(db.book(a.id).unwrap().title, "New A");
    assert_eq!(
        db.book(b.id).unwrap().title,
        b.title,
        "failed row untouched"
    );

    let s = scan_library(&db, &lib, &covers, |_| {}).unwrap();
    assert_eq!(s.updated, 0, "our own write is not seen as a change");
}

#[test]
fn saving_moves_the_file_and_keeps_the_book() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("books");
    epub(&root.join("a.epub"), "Alpha");
    epub(&root.join("b.epub"), "Beta");
    let db = Db::open(&dir.path().join("lib.db")).unwrap();
    let id = db.add_library("Books", &root, LibraryKind::Books).unwrap();
    let covers = dir.path().join("covers");
    scan_library(&db, &db.library(id).unwrap(), &covers, |_| {}).unwrap();
    db.set_library_format(id, Some("{series}/{authors} - {title}"))
        .unwrap();
    let lib = db.library(id).unwrap();

    let books = db.books(&BookQuery::default()).unwrap();
    let (a, b) = (&books[0], &books[1]);
    let edit = |t: &str| BookEdit {
        title: t.into(),
        authors: vec!["Author".into()],
        series: Some("Saga".into()),
        ..Default::default()
    };
    calibrs_core::edit::save_book(&db, a.id, &edit("Same")).unwrap();
    let moved = db.book(a.id).unwrap();
    assert_eq!(moved.path, root.join("Saga/Author - Same.epub"));
    assert!(moved.path.exists() && !a.path.exists());

    // A second book with the same target is refused, not overwritten.
    calibrs_core::edit::save_book(&db, b.id, &edit("Same")).unwrap();
    assert_eq!(db.book(b.id).unwrap().path, b.path);
    assert!(b.path.exists());

    let s = scan_library(&db, &lib, &covers, |_| {}).unwrap();
    assert_eq!((s.added, s.updated, s.removed), (0, 0, 0));
}
