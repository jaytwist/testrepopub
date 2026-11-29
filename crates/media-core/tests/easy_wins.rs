//! 「쉬운 것부터」: damaged files in one go, folders that are (almost) the same decided a pair at
//! a time — what only the dropped folder had moves into the one that stays — and a decision is
//! carried out only if both folders are still as they were shown (the user may have changed
//! them in the file manager).

use std::fs;
use std::path::Path;

use media_core::db::Scope;
use media_core::folders::{self, FolderRef, PairDecision};
use media_core::scanner::{self, ScanOptions};
use media_core::{cleanup, identity, journal, volumes, Db, Progress, StopFlag};

mod common;
use common::*;

fn quiet(_: Progress) {}

fn jpeg(p: &Path, seed: u32) {
    write_jpeg(p, &picture(seed, 640, 480), Some(("2016:08:01 10:00:00", "Canon", "EOS")));
}

fn world() -> (tempfile::TempDir, std::path::PathBuf, Db, StopFlag) {
    let tmp = tempfile::tempdir().unwrap();
    let e = drive(tmp.path(), "diskE");
    // A: 20 photos. B: 19 of them and one of its own. C: an exact copy of A.
    for i in 0..20 {
        jpeg(&e.join(format!("사진/Salem/{i:02}.jpg")), 100 + i);
    }
    fs::create_dir_all(e.join("복구/Salem 복사")).unwrap();
    for i in 0..19 {
        fs::copy(e.join(format!("사진/Salem/{i:02}.jpg")), e.join(format!("복구/Salem 복사/{i:02}.jpg"))).unwrap();
    }
    jpeg(&e.join("복구/Salem 복사/only_here.jpg"), 900);
    let db = Db::open(tmp.path().join("app/library.db")).unwrap();
    let conn = db.conn().unwrap();
    volumes::add_source(&conn, &e).unwrap();
    let stop = StopFlag::new();
    scanner::scan_all(&db, &ScanOptions::default(), &stop, &quiet).unwrap();
    identity::backfill_prehashes(&conn).unwrap();
    (tmp, e, db, stop)
}

#[test]
fn a_pair_decided_merges_what_only_the_dropped_folder_had() {
    let (_tmp, e, db, stop) = world();
    let conn = db.conn().unwrap();
    let found = folders::find_with(&conn, 0.90).unwrap();
    let pairs = folders::pairs(&conn, &found).unwrap();
    let p = pairs.iter().find(|p| p.b.rel_dir.ends_with("Salem 복사") || p.a.rel_dir.ends_with("Salem 복사")).expect("the pair is found");
    assert!(!p.exact && p.ratio >= 0.9, "{p:?}");
    assert_eq!((p.shared, p.only_a + p.only_b), (19, 2), "{p:?}");
    // The user keeps 사진/Salem and drops the recovered copy.
    let (keep, drop) = if p.a.rel_dir == "사진/Salem" { (&p.a, &p.b) } else { (&p.b, &p.a) };
    let d = PairDecision {
        key: p.key.clone(),
        keep: FolderRef { volume_id: keep.volume_id, rel_dir: keep.rel_dir.clone() },
        drop: FolderRef { volume_id: drop.volume_id, rel_dir: drop.rel_dir.clone() },
        state: p.state.clone(),
    };
    let rep = folders::resolve_pairs(&db, &[d], true, &ScanOptions::default(), &stop, &quiet).unwrap();
    assert!(rep.changed.is_empty(), "{rep:?}");
    assert_eq!((rep.removed.files, rep.merged), (19, 1), "{rep:?}");
    assert!(!e.join("복구/Salem 복사").exists(), "the dropped folder is gone");
    assert!(e.join("사진/Salem/only_here.jpg").is_file(), "its own photo moved into the folder that stays");
    for i in 0..20 {
        assert!(e.join(format!("사진/Salem/{i:02}.jpg")).is_file());
    }
    // Undone: all back as it was.
    journal::undo_batch(&conn, &rep.merge_batch).unwrap();
    journal::undo_batch(&conn, &rep.removed.batch_id).unwrap();
    assert!(e.join("복구/Salem 복사/only_here.jpg").is_file() && e.join("복구/Salem 복사/03.jpg").is_file());
    assert!(!e.join("사진/Salem/only_here.jpg").exists());
}

#[test]
fn a_folder_changed_in_the_file_manager_is_not_touched() {
    let (_tmp, e, db, stop) = world();
    let conn = db.conn().unwrap();
    let found = folders::find_with(&conn, 0.90).unwrap();
    let p = folders::pairs(&conn, &found).unwrap().into_iter().find(|p| p.b.rel_dir.ends_with("Salem 복사") || p.a.rel_dir.ends_with("Salem 복사")).unwrap();
    let (keep, drop) = if p.a.rel_dir == "사진/Salem" { (p.a.clone(), p.b.clone()) } else { (p.b.clone(), p.a.clone()) };
    let d = PairDecision {
        key: p.key.clone(),
        keep: FolderRef { volume_id: keep.volume_id, rel_dir: keep.rel_dir.clone() },
        drop: FolderRef { volume_id: drop.volume_id, rel_dir: drop.rel_dir.clone() },
        state: p.state.clone(),
    };
    // Meanwhile, in the file manager: one photo of the dropped folder deleted, a new one put in.
    fs::remove_file(e.join("복구/Salem 복사/05.jpg")).unwrap();
    jpeg(&e.join("복구/Salem 복사/new.jpg"), 950);
    let rep = folders::resolve_pairs(&db, &[d], true, &ScanOptions::default(), &stop, &quiet).unwrap();
    assert_eq!(rep.changed, vec![p.key.clone()], "{rep:?}");
    assert_eq!((rep.removed.files, rep.merged), (0, 0));
    assert!(e.join("복구/Salem 복사/new.jpg").is_file() && e.join("복구/Salem 복사/06.jpg").is_file());
    // Listed again, the pair shows what is there now.
    let again = folders::pairs(&conn, &folders::find_with(&conn, 0.90).unwrap()).unwrap();
    let q = again.iter().find(|q| q.key == p.key).expect("still a pair");
    assert_ne!(q.state, p.state);
}

#[test]
fn damaged_files_and_bursts_in_one_go() {
    let tmp = tempfile::tempdir().unwrap();
    let e = drive(tmp.path(), "diskE");
    // Big enough that a hole after the first 64 KiB leaves the fingerprint as it is.
    write_jpeg(&e.join("사진/a.jpg"), &picture(1, 3000, 2000), Some(("2016:08:01 10:00:00", "Canon", "EOS")));
    let good = fs::read(e.join("사진/a.jpg")).unwrap();
    assert!(good.len() > 200_000);
    let mut hole = good.clone();
    for b in &mut hole[100_000..100_000 + 2 * 4096] {
        *b = 0;
    }
    fs::create_dir_all(e.join("복구")).unwrap();
    fs::write(e.join("복구/a.jpg"), &hole).unwrap(); // a good copy exists
    fs::write(e.join("복구/cut.jpg"), &good[..good.len() / 2]).unwrap(); // the same size as no other: alone
    let db = Db::open(tmp.path().join("app/library.db")).unwrap();
    let conn = db.conn().unwrap();
    volumes::add_source(&conn, &e).unwrap();
    let stop = StopFlag::new();
    scanner::scan_all(&db, &ScanOptions::default(), &stop, &quiet).unwrap();
    identity::backfill_prehashes(&conn).unwrap();
    let tc = media_core::thumbs::ThumbCache::new(tmp.path().join("cache"));
    media_core::analysis::run(&db, &tc, None, 2, &stop, &media_core::analysis::PauseFlag::default(), &quiet).unwrap();

    let r = cleanup::readiness(&conn, None).unwrap();
    assert_eq!((r.files, r.unanalyzed, r.damage_unchecked), (3, 0, 0), "{r:?}");
    let s = media_core::damage::summary_in(&conn, None).unwrap();
    assert_eq!((s.total, s.with_copy, s.alone), (2, 1, 1), "{s:?}");
    assert_eq!(media_core::damage::all_ids_in(&conn, None, false).unwrap().len(), 1);
    let all = media_core::damage::all_ids_in(&conn, None, true).unwrap();
    assert_eq!(all.len(), 2);
    let vol: i64 = conn.query_row("SELECT id FROM volumes", [], |r| r.get(0)).unwrap();
    assert_eq!(media_core::damage::summary_in(&conn, Some(&Scope::new(vol, "사진"))).unwrap().total, 0);
    let rep = media_core::damage::delete_in(&db, &all, None, &stop, &quiet).unwrap();
    assert_eq!(rep.deleted, 2, "{rep:?}");
    assert!(e.join("사진/a.jpg").is_file() && !e.join("복구/a.jpg").exists() && !e.join("복구/cut.jpg").exists());

    // Bursts: only those inside the scope.
    let ids: Vec<i64> = conn.prepare("SELECT id FROM files WHERE missing = 0").unwrap().query_map([], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect();
    assert_eq!(ids.len(), 1);
    conn.execute("INSERT INTO bursts(file_id, burst_id, rank) VALUES (?, 1, 1)", [ids[0]]).unwrap();
    assert_eq!(cleanup::burst_extra_ids_in(&conn, Some(&Scope::new(vol, "사진"))).unwrap(), ids);
    assert!(cleanup::burst_extra_ids_in(&conn, Some(&Scope::new(vol, "복구"))).unwrap().is_empty());
}
