mod common;

use std::path::PathBuf;

use chrono::NaiveDateTime;
use nahshot_core::library::{album_of, write_new, Library};
use nahshot_core::model::{Filter, PrintId, Query, SortOrder};
use nahshot_core::CoreError;

use common::{lib, png};

fn t(s: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap()
}

fn t0() -> NaiveDateTime {
    t("2026-11-04 14:32:10")
}

fn ids(lib: &Library, q: &Query) -> Vec<PrintId> {
    lib.query(q).unwrap().into_iter().map(|p| p.id).collect()
}

fn query(filter: Filter, search: Option<&str>, order: SortOrder) -> Query {
    Query {
        filter,
        search: search.map(str::to_owned),
        order,
    }
}

#[test]
fn import_goes_to_month_folder_and_never_overwrites() {
    let (_d, lib) = lib();
    let a = lib.import_capture(&png(), t0()).unwrap();
    let b = lib.import_capture(&png(), t0()).unwrap();
    assert_eq!(
        a.path,
        lib.root().join("2026-11").join("2026-11-04_14-32-10.png")
    );
    assert_eq!(b.file_name, "2026-11-04_14-32-10_2.png");
    assert!(a.path.exists() && b.path.exists());
}

#[test]
fn import_recreates_deleted_root() {
    let (_d, lib) = lib();
    std::fs::remove_dir_all(lib.root()).ok();
    assert!(lib.import_capture(&png(), t0()).unwrap().path.exists());
}

#[test]
fn open_stores_absolute_root() {
    let (_d, lib) = lib();
    assert!(lib.root().is_absolute());
}

#[test]
fn album_move_is_a_real_folder_move() {
    let (_d, lib) = lib();
    let p = lib.import_capture(&png(), t0()).unwrap();
    lib.create_album("Bugs").unwrap();
    lib.move_to_album(&[p.id], "Bugs").unwrap();
    let p2 = lib.get(p.id).unwrap();
    assert_eq!(p2.album.as_deref(), Some("Bugs"));
    assert_eq!(
        p2.path,
        lib.root().join("Albums").join("Bugs").join(&p.file_name)
    );
    assert!(p2.path.exists() && !p.path.exists());
    lib.remove_from_album(&[p.id]).unwrap();
    assert_eq!(lib.get(p.id).unwrap().path, p.path);
    assert!(p.path.exists());
}

#[test]
fn move_into_album_with_same_name_file_gets_suffix() {
    let (_d, lib) = lib();
    let a = lib.import_capture(&png(), t0()).unwrap();
    // Same file name as `a`, but living in a different month folder.
    let b = lib
        .import_capture(&png(), t("2026-12-04 14:32:10"))
        .unwrap();
    let b = lib.rename(b.id, "2026-11-04_14-32-10").unwrap();
    assert_eq!(b.file_name, a.file_name);
    assert_ne!(b.path, a.path);

    lib.create_album("X").unwrap();
    lib.move_to_album(&[a.id, b.id], "X").unwrap();
    let (a2, b2) = (lib.get(a.id).unwrap(), lib.get(b.id).unwrap());
    assert_eq!(a2.file_name, "2026-11-04_14-32-10.png");
    assert_eq!(b2.file_name, "2026-11-04_14-32-10_2.png");
    assert!(a2.path.exists() && b2.path.exists());
}

#[test]
fn invalid_album_name_creates_nothing() {
    let (_d, lib) = lib();
    assert!(matches!(
        lib.create_album("a/b"),
        Err(CoreError::InvalidName(_))
    ));
    assert!(matches!(
        lib.create_album("con"),
        Err(CoreError::InvalidName(_))
    ));
    assert!(lib.albums().unwrap().is_empty());
}

#[test]
fn create_album_twice_fails_and_albums_are_sorted() {
    let (_d, lib) = lib();
    lib.create_album("Zeta").unwrap();
    lib.create_album("Alfa").unwrap();
    assert!(matches!(
        lib.create_album("Alfa"),
        Err(CoreError::AlbumExists(_))
    ));
    assert_eq!(lib.albums().unwrap(), vec!["Alfa", "Zeta"]);
}

#[test]
fn rename_album_updates_paths() {
    let (_d, lib) = lib();
    let p = lib.import_capture(&png(), t0()).unwrap();
    lib.create_album("A").unwrap();
    lib.move_to_album(&[p.id], "A").unwrap();
    assert_eq!(lib.rename_album("A", "B").unwrap(), "B");
    let p2 = lib.get(p.id).unwrap();
    assert_eq!(p2.album.as_deref(), Some("B"));
    assert!(p2.path.exists());
    assert_eq!(lib.albums().unwrap(), vec!["B"]);
}

#[test]
fn rename_album_onto_existing_fails() {
    let (_d, lib) = lib();
    lib.create_album("A").unwrap();
    lib.create_album("B").unwrap();
    assert!(matches!(
        lib.rename_album("A", "B"),
        Err(CoreError::AlbumExists(_))
    ));
}

#[test]
fn delete_album_returns_prints_to_month_folder() {
    let (_d, lib) = lib();
    let p = lib.import_capture(&png(), t0()).unwrap();
    lib.create_album("Bugs").unwrap();
    lib.move_to_album(&[p.id], "Bugs").unwrap();
    lib.delete_album("Bugs").unwrap();
    let p2 = lib.get(p.id).unwrap();
    assert_eq!(p2.path, p.path);
    assert!(p2.path.exists());
    assert!(!lib.root().join("Albums").join("Bugs").exists());
    assert!(lib.albums().unwrap().is_empty());
}

#[test]
fn delete_album_keeps_folder_with_foreign_files() {
    let (_d, lib) = lib();
    let p = lib.import_capture(&png(), t0()).unwrap();
    lib.create_album("Bugs").unwrap();
    lib.move_to_album(&[p.id], "Bugs").unwrap();
    let note = lib.root().join("Albums").join("Bugs").join("notes.txt");
    std::fs::write(&note, b"keep me").unwrap();
    lib.delete_album("Bugs").unwrap();
    assert!(note.exists());
    let p2 = lib.get(p.id).unwrap();
    assert!(p2.path.exists());
    assert_eq!(p2.album, None);
}

#[test]
fn rename_renames_file_on_disk() {
    let (_d, lib) = lib();
    let p = lib.import_capture(&png(), t0()).unwrap();
    let r = lib.rename(p.id, "tela de login").unwrap();
    assert_eq!(r.file_name, "tela de login.png");
    assert_eq!(r.path, p.path.with_file_name("tela de login.png"));
    assert!(r.path.exists() && !p.path.exists());
    assert_eq!(lib.get(p.id).unwrap().file_name, "tela de login.png");
    assert!(matches!(
        lib.rename(p.id, "a?b"),
        Err(CoreError::InvalidName(_))
    ));
    assert!(r.path.exists());
}

#[test]
fn rename_onto_taken_name_gets_suffix() {
    let (_d, lib) = lib();
    let a = lib.import_capture(&png(), t0()).unwrap();
    let b = lib.import_capture(&png(), t0()).unwrap();
    lib.rename(a.id, "x").unwrap();
    let rb = lib.rename(b.id, "x").unwrap();
    assert_eq!(rb.file_name, "x_2.png");
}

#[test]
fn query_filters_search_and_order() {
    let (_d, lib) = lib();
    let p1 = lib
        .import_capture(&png(), t("2026-11-04 10:00:00"))
        .unwrap();
    let p2 = lib
        .import_capture(&png(), t("2026-11-04 11:00:00"))
        .unwrap();
    let p3 = lib
        .import_capture(&png(), t("2026-11-04 12:00:00"))
        .unwrap();
    lib.set_favorite(&[p2.id], true).unwrap();
    lib.add_tag(&[p3.id], "figma").unwrap();
    lib.create_album("Trabalho").unwrap();
    lib.move_to_album(&[p1.id], "Trabalho").unwrap();

    let newest = SortOrder::NewestFirst;
    let oldest = SortOrder::OldestFirst;
    assert_eq!(
        ids(&lib, &query(Filter::All, None, newest)),
        vec![p3.id, p2.id, p1.id]
    );
    assert_eq!(
        ids(&lib, &query(Filter::All, None, oldest)),
        vec![p1.id, p2.id, p3.id]
    );
    assert_eq!(
        ids(&lib, &query(Filter::Favorites, None, newest)),
        vec![p2.id]
    );
    assert_eq!(
        ids(&lib, &query(Filter::Tag("figma".into()), None, newest)),
        vec![p3.id]
    );
    assert_eq!(
        ids(&lib, &query(Filter::Album("Trabalho".into()), None, newest)),
        vec![p1.id]
    );
    assert_eq!(
        ids(&lib, &query(Filter::All, Some("FIG"), newest)),
        vec![p3.id]
    );
    assert_eq!(
        ids(&lib, &query(Filter::All, Some("trab"), newest)),
        vec![p1.id]
    );
    assert_eq!(
        ids(&lib, &query(Filter::All, Some("2026-11-04"), newest)).len(),
        3
    );
}

#[test]
#[ignore = "uses the real Recycle Bin"]
fn delete_removes_from_gallery() {
    let (_d, lib) = lib();
    let p = lib.import_capture(&png(), t0()).unwrap();
    lib.delete(&[p.id]).unwrap();
    assert!(matches!(lib.get(p.id), Err(CoreError::PrintNotFound(_))));
    assert!(!p.path.exists());
}

#[test]
fn album_of_detects_direct_children_only() {
    let root = PathBuf::from("R");
    let albums = root.join("Albums");
    let inside = albums.join("Bugs").join("a.png");
    assert_eq!(album_of(&albums, &inside).as_deref(), Some("Bugs"));
    assert_eq!(album_of(&albums, &root.join("2026-11").join("a.png")), None);
    assert_eq!(album_of(&albums, &albums.join("a.png")), None);
}

#[test]
fn move_to_album_skips_prints_already_there() {
    let (_d, lib) = lib();
    let p = lib.import_capture(&png(), t0()).unwrap();
    lib.create_album("Bugs").unwrap();
    lib.move_to_album(&[p.id], "Bugs").unwrap();
    let before = lib.get(p.id).unwrap();
    lib.move_to_album(&[p.id], "Bugs").unwrap();
    assert_eq!(lib.get(p.id).unwrap(), before);
}

#[test]
fn album_names_resolve_case_insensitively() {
    let (_d, lib) = lib();
    let p = lib.import_capture(&png(), t0()).unwrap();
    lib.create_album("Bugs").unwrap();
    lib.move_to_album(&[p.id], "bugs").unwrap();
    let moved = lib.get(p.id).unwrap();
    assert_eq!(moved.album.as_deref(), Some("Bugs"));

    assert_eq!(lib.rename_album("BUGS", "Work").unwrap(), "Work");
    let renamed = lib.get(p.id).unwrap();
    assert_eq!(renamed.album.as_deref(), Some("Work"));
    assert!(renamed.path.exists());

    lib.delete_album("work").unwrap();
    let back = lib.get(p.id).unwrap();
    assert_eq!(back.album, None);
    assert!(back.path.exists());
    assert!(lib.albums().unwrap().is_empty());
    assert!(matches!(
        lib.delete_album("nope"),
        Err(CoreError::AlbumNotFound(_))
    ));
}

#[test]
fn relocate_with_move_preserves_structure() {
    let (d, mut lib) = lib();
    let month = lib.import_capture(&png(), t0()).unwrap();
    let album = lib
        .import_capture(&png(), t("2026-10-01 08:00:00"))
        .unwrap();
    lib.create_album("Bugs").unwrap();
    lib.move_to_album(&[album.id], "Bugs").unwrap();

    let new_root = d.path().join("new");
    let report = lib.relocate(new_root.clone(), true).unwrap();
    assert_eq!(report.moved, 2);
    assert!(report.failed.is_empty());
    assert_eq!(lib.root(), new_root);

    let month = lib.get(month.id).unwrap();
    assert_eq!(
        month.path,
        new_root.join("2026-11").join("2026-11-04_14-32-10.png")
    );
    let album = lib.get(album.id).unwrap();
    assert_eq!(
        album.path,
        new_root
            .join("Albums")
            .join("Bugs")
            .join("2026-10-01_08-00-00.png")
    );
    assert_eq!(album.album.as_deref(), Some("Bugs"));
    assert!(month.path.exists() && album.path.exists());
    assert_eq!(lib.albums().unwrap(), vec!["Bugs"]);
    assert_eq!(lib.sync().unwrap().removed, 0);
}

#[test]
fn relocate_without_move_keeps_old_prints_visible() {
    let (d, mut lib) = lib();
    let old = lib.import_capture(&png(), t0()).unwrap();
    let new_root = d.path().join("new");
    let report = lib.relocate(new_root.clone(), false).unwrap();
    assert_eq!(report.moved, 0);
    assert_eq!(lib.root(), new_root);

    let all = query(Filter::All, None, SortOrder::NewestFirst);
    assert_eq!(ids(&lib, &all), vec![old.id]);
    assert_eq!(lib.sync().unwrap().removed, 0);
    assert_eq!(lib.get(old.id).unwrap().path, old.path);
    assert!(old.path.exists());
    // New captures land under the new root.
    let new = lib.import_capture(&png(), t0()).unwrap();
    assert!(new.path.starts_with(&new_root));
}

#[test]
#[cfg(windows)]
fn relocate_counts_failures_without_aborting() {
    use std::os::windows::fs::OpenOptionsExt;

    let (d, mut lib) = lib();
    let locked = lib.import_capture(&png(), t0()).unwrap();
    let free = lib
        .import_capture(&png(), t("2026-11-05 09:00:00"))
        .unwrap();
    // No sharing at all: the file can be neither renamed nor deleted while open.
    let _handle = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&locked.path)
        .unwrap();

    let new_root = d.path().join("new");
    let report = lib.relocate(new_root.clone(), true).unwrap();
    assert_eq!(report.moved, 1);
    assert_eq!(report.failed, vec![locked.path.clone()]);
    assert_eq!(lib.get(locked.id).unwrap().path, locked.path);
    assert!(locked.path.exists());
    let free = lib.get(free.id).unwrap();
    assert!(free.path.starts_with(&new_root) && free.path.exists());
    // No half-moved copy or placeholder is left behind.
    assert!(!new_root.join("2026-11").join(&locked.file_name).exists());
}

/// Unix has no exclusive opens: a folder without write permission is what keeps a
/// print from being moved (or deleted) there.
#[test]
#[cfg(unix)]
fn relocate_counts_failures_without_aborting() {
    use std::os::unix::fs::PermissionsExt;

    let (d, mut lib) = lib();
    let locked = lib.import_capture(&png(), t0()).unwrap();
    let free = lib
        .import_capture(&png(), t("2026-12-05 09:00:00"))
        .unwrap();
    let locked_dir = locked.path.parent().unwrap().to_path_buf();
    assert_ne!(Some(locked_dir.as_path()), free.path.parent());
    let set_mode = |mode| {
        std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(mode)).unwrap()
    };
    set_mode(0o555);
    // Root ignores permissions, so the test would prove nothing there.
    let probe = locked_dir.join(".probe");
    if std::fs::write(&probe, "").is_ok() {
        let _ = std::fs::remove_file(&probe);
        set_mode(0o755);
        eprintln!("skipped: running as root, permissions are not enforced");
        return;
    }

    let new_root = d.path().join("new");
    let report = lib.relocate(new_root.clone(), true);
    set_mode(0o755);
    let report = report.unwrap();
    assert_eq!(report.moved, 1);
    assert_eq!(report.failed, vec![locked.path.clone()]);
    assert_eq!(lib.get(locked.id).unwrap().path, locked.path);
    assert!(locked.path.exists());
    let free = lib.get(free.id).unwrap();
    assert!(free.path.starts_with(&new_root) && free.path.exists());
    // No half-moved copy or placeholder is left behind.
    assert!(!new_root.join("2026-11").join(&locked.file_name).exists());
}

#[test]
fn relocate_leaves_prints_outside_old_root_alone() {
    let (d, mut lib) = lib();
    let p = lib.import_capture(&png(), t0()).unwrap();
    let first = d.path().join("first");
    lib.relocate(first.clone(), false).unwrap();
    let report = lib.relocate(d.path().join("second"), true).unwrap();
    assert_eq!(report.moved, 0);
    assert!(report.failed.is_empty());
    assert_eq!(lib.get(p.id).unwrap().path, p.path);
}

#[test]
fn relocate_to_same_root_moves_nothing() {
    let (_d, mut lib) = lib();
    let p = lib.import_capture(&png(), t0()).unwrap();
    let root = lib.root().to_path_buf();
    let report = lib.relocate(root, true).unwrap();
    assert_eq!(report.moved, 0);
    let p2 = lib.get(p.id).unwrap();
    assert_eq!(p2.path, p.path);
    assert_eq!(p2.file_name, "2026-11-04_14-32-10.png");
}

#[test]
fn relocate_to_same_root_spelled_differently_moves_nothing() {
    let (_d, mut lib) = lib();
    let p = lib.import_capture(&png(), t0()).unwrap();
    let upper = PathBuf::from(lib.root().to_string_lossy().to_uppercase());
    assert_eq!(lib.relocate(upper, true).unwrap().moved, 0);
    assert_eq!(lib.get(p.id).unwrap().path, p.path);
}

#[test]
fn write_new_never_overwrites() {
    let d = tempfile::tempdir().unwrap();
    let a = write_new(d.path(), "a.png", b"one").unwrap();
    let b = write_new(d.path(), "a.png", b"two").unwrap();
    assert_eq!(a, d.path().join("a.png"));
    assert_eq!(b, d.path().join("a_2.png"));
    assert_eq!(std::fs::read(a).unwrap(), b"one");
    assert_eq!(std::fs::read(b).unwrap(), b"two");
}

#[test]
fn adopt_moves_unsaved_pngs_into_month_folders_and_registers_them() {
    let (d, lib) = lib();
    let unsaved = d.path().join("unsaved");
    std::fs::create_dir_all(&unsaved).unwrap();
    std::fs::write(unsaved.join("2026-10-01_08-00-00.png"), png()).unwrap();
    std::fs::write(unsaved.join("notes.txt"), b"x").unwrap();
    // A print with the same name already sits in the month folder: never overwrite it.
    let month = lib.root().join("2026-10");
    std::fs::create_dir_all(&month).unwrap();
    std::fs::write(month.join("2026-10-01_08-00-00.png"), b"older").unwrap();

    assert_eq!(lib.adopt(&unsaved).unwrap(), 1);
    assert!(!unsaved.join("2026-10-01_08-00-00.png").exists());
    assert!(unsaved.join("notes.txt").exists());
    assert_eq!(
        std::fs::read(month.join("2026-10-01_08-00-00.png")).unwrap(),
        b"older"
    );
    let adopted = month.join("2026-10-01_08-00-00_2.png");
    assert_eq!(std::fs::read(&adopted).unwrap(), png());
    let all = lib.query(&Query::default()).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].path, adopted);
    assert_eq!(all[0].captured_at, t("2026-10-01 08:00:00"));
}

#[test]
fn adopt_without_folder_does_nothing() {
    let (d, lib) = lib();
    assert_eq!(lib.adopt(&d.path().join("missing")).unwrap(), 0);
}

#[test]
fn import_reports_a_written_but_unregistered_file() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("db.sqlite");
    let lib = Library::open(dir.path().join("root"), &db).unwrap();
    // Break the store behind the library's back so only the insert fails.
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute_batch("DROP TABLE print_tags; DROP TABLE prints;")
        .unwrap();
    match lib.import_capture(&png(), t0()) {
        Err(CoreError::Unregistered { path, .. }) => {
            assert_eq!(std::fs::read(path).unwrap(), png());
        }
        other => panic!("expected Unregistered, got {other:?}"),
    }
}

#[test]
fn favorite_and_tag_apply_to_many_prints_at_once() {
    let (_d, lib) = lib();
    let a = lib
        .import_capture(&png(), t("2026-11-04 10:00:00"))
        .unwrap();
    let b = lib
        .import_capture(&png(), t("2026-11-04 11:00:00"))
        .unwrap();
    let c = lib
        .import_capture(&png(), t("2026-11-04 12:00:00"))
        .unwrap();

    lib.set_favorite(&[a.id, c.id], true).unwrap();
    lib.add_tag(&[a.id, b.id], "bug").unwrap();
    let newest = SortOrder::NewestFirst;
    assert_eq!(
        ids(&lib, &query(Filter::Favorites, None, newest)),
        vec![c.id, a.id]
    );
    assert_eq!(
        ids(&lib, &query(Filter::Tag("bug".into()), None, newest)),
        vec![b.id, a.id]
    );

    lib.set_favorite(&[a.id, c.id], false).unwrap();
    assert!(ids(&lib, &query(Filter::Favorites, None, newest)).is_empty());
    // Tagging twice is harmless.
    lib.add_tag(&[a.id], "bug").unwrap();
    assert_eq!(lib.get(a.id).unwrap().tags, vec!["bug".to_string()]);
}

#[test]
fn batch_with_an_unknown_print_changes_nothing() {
    let (_d, lib) = lib();
    let a = lib.import_capture(&png(), t0()).unwrap();
    let ghost = PrintId(a.id.0 + 1000);

    assert!(matches!(
        lib.set_favorite(&[a.id, ghost], true),
        Err(CoreError::PrintNotFound(_))
    ));
    assert!(matches!(
        lib.add_tag(&[a.id, ghost], "x"),
        Err(CoreError::PrintNotFound(_))
    ));
    let p = lib.get(a.id).unwrap();
    assert!(!p.favorite);
    assert!(p.tags.is_empty());
    assert!(lib.tags().unwrap().is_empty());
}
