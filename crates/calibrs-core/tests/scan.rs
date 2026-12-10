use calibrs_core::Db;
use calibrs_core::db::BookQuery;
use calibrs_core::model::{BookEdit, LibraryKind, SortBy};
use calibrs_core::scan::{ScanEvent, scan_library};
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
        f.db.series_list(Some(f.lib.id), None, SortBy::Title)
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
        f.db.series_list(None, None, SortBy::Title)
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
