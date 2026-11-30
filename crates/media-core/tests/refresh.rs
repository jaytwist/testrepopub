//! 「새로 고침」: what the user deleted or added in the file manager shows after a quick look at
//! the folder again — and the "+N" of the same photo follows.

use std::fs;

use media_core::db::{self, FileFilter};
use media_core::scanner::{self, Mode, ScanOptions};
use media_core::{identity, volumes, Db, Progress, StopFlag};

mod common;
use common::*;

fn quiet(_: Progress) {}

#[test]
fn a_quick_look_sees_what_changed_in_the_file_manager() {
    let tmp = tempfile::tempdir().unwrap();
    let e = drive(tmp.path(), "diskE");
    write_jpeg(&e.join("사진/a.jpg"), &picture(1, 800, 600), Some(("2020:01:01 10:00:00", "Canon", "EOS")));
    fs::create_dir_all(e.join("복구")).unwrap();
    fs::copy(e.join("사진/a.jpg"), e.join("복구/f1.jpg")).unwrap();
    fs::copy(e.join("사진/a.jpg"), e.join("복구/f2.jpg")).unwrap();
    let db = Db::open(tmp.path().join("app/library.db")).unwrap();
    let mut conn = db.conn().unwrap();
    let sid = volumes::add_source(&conn, &e).unwrap();
    let stop = StopFlag::new();
    scanner::scan_all(&db, &ScanOptions::default(), &stop, &quiet).unwrap();
    identity::backfill_prehashes(&conn).unwrap();
    identity::refresh_roles(&mut conn).unwrap();
    let same = |conn: &media_core::rusqlite::Connection| -> i64 {
        db::query_grid(conn, &FileFilter { stack_copies: true, ..Default::default() }, 0, 10).unwrap().iter().map(|g| g.same).max().unwrap_or(0)
    };
    assert_eq!(same(&conn), 2);

    // In the file manager: one copy deleted, a new photo put in.
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::remove_file(e.join("복구/f2.jpg")).unwrap();
    write_jpeg(&e.join("복구/new.jpg"), &picture(2, 800, 600), Some(("2020:01:02 10:00:00", "Canon", "EOS")));
    // Only that folder, the quick way.
    let st = scanner::scan_with(&db, sid, Some("복구"), &ScanOptions::default(), Mode::Auto, &stop, &quiet).unwrap();
    assert_eq!((st.added, st.missing), (1, 1), "{st:?}");
    identity::refresh_roles(&mut conn).unwrap();
    assert_eq!(same(&conn), 1, "the +N follows");
    let shown = db::query_grid(&conn, &FileFilter::default(), 0, 10).unwrap();
    assert!(shown.iter().any(|g| g.name == "new.jpg") && !shown.iter().any(|g| g.name == "f2.jpg"));
}
