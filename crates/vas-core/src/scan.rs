//! Registering the images of a folder in its inventory.
//!
//! Identity is the full BLAKE3 of the bytes, computed by the caller's hash function (Media
//! Organizer's own, so both tools agree). A file whose size and modification time match its
//! recorded location is not read again.
//!
//! - same bytes, new path, old path gone   → moved: same asset, metadata intact
//! - same bytes at another path as well    → one asset with several locations
//! - new bytes at a known path             → a new asset (`supersedes` the old one); the old
//!   asset keeps its metadata and becomes absent if it has no other location
//! - path gone                             → the location is dropped; with none left the asset
//!   is `absent`, never deleted
//! - a file that cannot be read            → reported; its record is left as it was
//!
//! Skipped: dot-folders and dot-files (including `.vas`), symbolic links, and — when scanning
//! recursively — subfolders that have their own `.vas` inventory.

use crate::inventory::{Asset, Inventory, Location, Presence};
use crate::{ext_of, VAS_DIR};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub type HashFn<'a> = &'a dyn Fn(&Path) -> Result<String, String>;

#[derive(Debug, Default, Serialize)]
pub struct ScanReport {
    pub files: usize,
    pub new: Vec<String>,
    pub changed: Vec<String>,
    pub moved: Vec<(String, String)>,
    pub copies: Vec<String>,
    /// Content that had been absent and is back (same asset, metadata intact).
    pub rediscovered: Vec<String>,
    pub missing: Vec<String>,
    pub unchanged: usize,
    pub hashed: usize,
    /// Images registered but not viewable by Claude Code (HEIC, TIFF, BMP, AVIF…).
    pub not_viewable: Vec<String>,
    pub errors: Vec<(String, String)>,
    pub skipped_inventories: Vec<String>,
    pub assets_present: usize,
    pub assets_absent: usize,
}

struct Found {
    rel: String,
    abs: PathBuf,
    size: u64,
    mtime_ns: i64,
}

fn mtime_ns(md: &fs::Metadata) -> i64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

pub fn media_type(ext: &str) -> String {
    match ext {
        "jpg" | "jpeg" | "jpe" | "jfif" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "heic" | "heif" => "image/heif",
        "avif" => "image/avif",
        _ => "application/octet-stream",
    }
    .into()
}

fn walk(
    root: &Path,
    dir: &Path,
    rel: &str,
    recursive: bool,
    exts: &[&str],
    out: &mut Vec<Found>,
    rep: &mut ScanReport,
) {
    let rd = match fs::read_dir(dir) {
        Ok(r) => r,
        Err(e) => {
            rep.errors.push((if rel.is_empty() { ".".into() } else { rel.into() }, format!("cannot list folder: {e}")));
            return;
        }
    };
    let mut entries: Vec<_> = rd.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let os = e.file_name();
        let Some(name) = os.to_str() else {
            rep.errors.push((format!("{rel}/{}", os.to_string_lossy()), "name is not valid Unicode; skipped".into()));
            continue;
        };
        if name.starts_with('.') || name.starts_with('$') {
            continue;
        }
        let child_rel = if rel.is_empty() { name.to_string() } else { format!("{rel}/{name}") };
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let path = e.path();
        if ft.is_dir() {
            if !recursive {
                continue;
            }
            if path.join(VAS_DIR).join("inventory.json").is_file() {
                rep.skipped_inventories.push(child_rel);
                continue;
            }
            walk(root, &path, &child_rel, recursive, exts, out, rep);
        } else if ft.is_file() && exts.contains(&ext_of(name).as_str()) {
            match fs::metadata(&path) {
                Ok(md) => out.push(Found { rel: child_rel, abs: path, size: md.len(), mtime_ns: mtime_ns(&md) }),
                Err(err) => rep.errors.push((child_rel, err.to_string())),
            }
        }
    }
    let _ = root;
}

/// Counts what a scan would see, without hashing or writing anything.
pub fn preview(root: &Path, inv: Option<&Inventory>, recursive: bool, exts: &[&str]) -> ScanReport {
    let mut rep = ScanReport::default();
    let mut found = Vec::new();
    walk(root, root, "", recursive, exts, &mut found, &mut rep);
    rep.files = found.len();
    let known: BTreeMap<&str, &Location> = inv
        .map(|i| i.assets.iter().flat_map(|a| a.locations.iter().map(|l| (l.path.as_str(), l))).collect())
        .unwrap_or_default();
    let seen: BTreeSet<&str> = found.iter().map(|f| f.rel.as_str()).collect();
    for f in &found {
        match known.get(f.rel.as_str()) {
            Some(l) if l.size == f.size && l.mtime_ns == f.mtime_ns => rep.unchanged += 1,
            Some(_) => rep.changed.push(f.rel.clone()),
            None => rep.new.push(f.rel.clone()),
        }
        if !crate::is_viewable(&f.rel) {
            rep.not_viewable.push(f.rel.clone());
        }
    }
    rep.missing = known.keys().filter(|p| !seen.contains(*p)).map(|p| p.to_string()).collect();
    rep
}

/// Brings the inventory in line with the folder. Never opens a file for writing.
pub fn scan(root: &Path, inv: &mut Inventory, exts: &[&str], hash: HashFn, now: &str) -> ScanReport {
    let mut rep = ScanReport::default();
    let mut found = Vec::new();
    walk(root, root, "", inv.settings.recursive, exts, &mut found, &mut rep);
    rep.files = found.len();

    // Where each path was before: path → (asset index, location).
    let mut before: BTreeMap<String, (usize, Location)> = BTreeMap::new();
    for (i, a) in inv.assets.iter().enumerate() {
        for l in &a.locations {
            before.insert(l.path.clone(), (i, l.clone()));
        }
    }
    let by_hash: BTreeMap<String, usize> =
        inv.assets.iter().enumerate().map(|(i, a)| (a.blake3.clone(), i)).collect();

    // Hash what changed; keep what did not.
    let mut now_at: Vec<(Found, String)> = Vec::new();
    let mut unreadable: BTreeSet<String> = BTreeSet::new();
    for f in found {
        if let Some((i, l)) = before.get(&f.rel) {
            if l.size == f.size && l.mtime_ns == f.mtime_ns {
                let h = inv.assets[*i].blake3.clone();
                now_at.push((f, h));
                continue;
            }
        }
        match hash(&f.abs) {
            Ok(h) => {
                rep.hashed += 1;
                now_at.push((f, h.to_ascii_lowercase()));
            }
            Err(e) => {
                rep.errors.push((f.rel.clone(), format!("cannot read: {e}")));
                unreadable.insert(f.rel);
            }
        }
    }

    // New locations per asset; new content becomes new assets.
    let mut locs: Vec<Vec<Location>> = vec![Vec::new(); inv.assets.len()];
    let mut new_assets: BTreeMap<String, (Vec<Location>, Option<String>)> = BTreeMap::new();
    let mut seen_paths: BTreeSet<String> = BTreeSet::new();
    for (f, h) in &now_at {
        seen_paths.insert(f.rel.clone());
        let loc = Location { path: f.rel.clone(), size: f.size, mtime_ns: f.mtime_ns };
        let prev = before.get(&f.rel);
        match by_hash.get(h) {
            Some(&i) => {
                match prev {
                    Some((pi, _)) if *pi == i => rep.unchanged += 1,
                    Some((pi, _)) => {
                        // This path held other bytes before and now holds bytes we already
                        // know: treat as a change of what is at the path.
                        rep.changed.push(f.rel.clone());
                        let _ = pi;
                    }
                    None => {} // classified below (moved or copy)
                }
                locs[i].push(loc);
            }
            None => {
                let supersedes = prev.map(|(pi, _)| inv.assets[*pi].asset_id.clone());
                if prev.is_some() {
                    rep.changed.push(f.rel.clone());
                } else {
                    rep.new.push(f.rel.clone());
                }
                let e = new_assets.entry(h.clone()).or_insert((Vec::new(), None));
                e.0.push(loc);
                if e.1.is_none() {
                    e.1 = supersedes;
                }
            }
        }
    }

    // Unreadable files keep the location they had.
    for p in &unreadable {
        if let Some((i, l)) = before.get(p) {
            locs[*i].push(l.clone());
            seen_paths.insert(p.clone());
        }
    }

    // Moves and copies of known content, and missing paths.
    for (i, a) in inv.assets.iter_mut().enumerate() {
        let old: BTreeSet<&str> = a.locations.iter().map(|l| l.path.as_str()).collect();
        let new: BTreeSet<&str> = locs[i].iter().map(|l| l.path.as_str()).collect();
        let gone: Vec<&str> = old.difference(&new).copied().collect();
        let mut gone_unclaimed: Vec<&str> = gone.iter().copied().filter(|p| !seen_paths.contains(*p)).collect();
        for p in new.difference(&old) {
            if before.contains_key(*p) {
                continue; // counted as changed above
            }
            if let Some(from) = gone_unclaimed.pop() {
                rep.moved.push((from.to_string(), p.to_string()));
            } else if a.presence == Presence::Absent {
                rep.rediscovered.push(p.to_string());
            } else {
                rep.copies.push(p.to_string());
            }
        }
        rep.missing.extend(gone_unclaimed.iter().map(|s| s.to_string()));

        let mut l = std::mem::take(&mut locs[i]);
        l.sort_by(|x, y| x.path.cmp(&y.path));
        if l.is_empty() {
            if a.presence == Presence::Present {
                a.last_paths = a.locations.iter().map(|x| x.path.clone()).collect();
            }
            a.presence = Presence::Absent;
        } else {
            a.presence = Presence::Present;
            a.last_paths.clear();
            a.last_seen = now.into();
        }
        a.locations = l;
    }

    for (h, (mut l, supersedes)) in new_assets {
        l.sort_by(|x, y| x.path.cmp(&y.path));
        let ext = ext_of(&l[0].path);
        inv.assets.push(Asset {
            asset_id: uuid::Uuid::new_v4().to_string(),
            blake3: h,
            bytes: l[0].size,
            media_type: media_type(&ext),
            presence: Presence::Present,
            locations: l,
            last_paths: Vec::new(),
            supersedes,
            first_seen: now.into(),
            last_seen: now.into(),
            applicability: Default::default(),
            fields: Default::default(),
            flags: Vec::new(),
            last_error: None,
        });
    }
    inv.assets.sort_by(|a, b| a.sort_key().cmp(b.sort_key()).then(a.asset_id.cmp(&b.asset_id)));

    for a in &inv.assets {
        match a.presence {
            Presence::Present => {
                rep.assets_present += 1;
                if a.viewable_path().is_none() {
                    rep.not_viewable.push(a.sort_key().to_string());
                }
            }
            Presence::Absent => rep.assets_absent += 1,
        }
    }
    rep.changed.sort();
    rep.changed.dedup();
    rep.new.sort();
    rep.missing.sort();
    rep
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const EXTS: &[&str] = &["jpg", "png", "heic"];

    fn h(p: &Path) -> Result<String, String> {
        let b = fs::read(p).map_err(|e| e.to_string())?;
        Ok(blake3::hash(&b).to_hex().to_string())
    }

    fn put(dir: &Path, rel: &str, bytes: &[u8]) {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        let mut f = fs::File::create(p).unwrap();
        f.write_all(bytes).unwrap();
    }

    fn run(dir: &Path, inv: &mut Inventory) -> ScanReport {
        scan(dir, inv, EXTS, &h, "now")
    }

    #[test]
    fn registers_moves_copies_edits_and_missing() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        put(root, "a.jpg", b"aaa");
        put(root, "b.png", b"bbb");
        put(root, "note.txt", b"not an image");
        let mut inv = Inventory::new("t");
        let r = run(root, &mut inv);
        assert_eq!((r.new.len(), inv.assets.len()), (2, 2));
        let a_id = inv.find("a.jpg").unwrap().asset_id.clone();

        // Rescan: nothing hashed again, nothing changes.
        let r = run(root, &mut inv);
        assert_eq!((r.unchanged, r.hashed, r.new.len()), (2, 0, 0));

        // Move and copy.
        fs::rename(root.join("a.jpg"), root.join("a-renamed.jpg")).unwrap();
        put(root, "copy-of-b.png", b"bbb");
        let r = run(root, &mut inv);
        assert_eq!(r.moved, vec![("a.jpg".into(), "a-renamed.jpg".into())]);
        assert_eq!(r.copies, vec!["copy-of-b.png".to_string()]);
        assert_eq!(inv.assets.len(), 2, "same bytes never make a second asset");
        assert_eq!(inv.find("a-renamed.jpg").unwrap().asset_id, a_id);
        assert_eq!(inv.find("b.png").unwrap().locations.len(), 2);

        // Edit in place: a new asset; the old one is kept as absent.
        put(root, "a-renamed.jpg", b"edited bytes");
        let r = run(root, &mut inv);
        assert_eq!(r.changed, vec!["a-renamed.jpg".to_string()]);
        let new = inv.find("a-renamed.jpg").unwrap();
        assert_ne!(new.asset_id, a_id);
        assert_eq!(new.supersedes.as_deref(), Some(a_id.as_str()));
        let old = inv.asset(&a_id).unwrap();
        assert_eq!(old.presence, Presence::Absent);
        assert_eq!(old.last_paths, vec!["a-renamed.jpg".to_string()]);

        // Delete: missing, kept as absent; bring it back: present again, same id.
        let b_id = inv.find("b.png").unwrap().asset_id.clone();
        fs::remove_file(root.join("b.png")).unwrap();
        fs::remove_file(root.join("copy-of-b.png")).unwrap();
        let r = run(root, &mut inv);
        assert_eq!(r.missing.len(), 2);
        assert_eq!(inv.asset(&b_id).unwrap().presence, Presence::Absent);
        put(root, "restored/b.png", b"bbb");
        inv.settings.recursive = true;
        let r = run(root, &mut inv);
        assert_eq!(r.rediscovered, vec!["restored/b.png".to_string()]);
        let b = inv.asset(&b_id).unwrap();
        assert_eq!(b.presence, Presence::Present);
        assert_eq!(b.locations[0].path, "restored/b.png");
    }

    #[test]
    fn recursion_is_optional_and_skips_dot_folders_and_other_inventories() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        put(root, "top.jpg", b"1");
        put(root, "sub/deep.jpg", b"2");
        put(root, ".vas/work/preview.jpg", b"3");
        put(root, ".hidden/x.jpg", b"4");
        put(root, "other/.vas/inventory.json", b"{}");
        put(root, "other/o.jpg", b"5");
        let mut inv = Inventory::new("t");
        run(root, &mut inv);
        assert_eq!(inv.assets.len(), 1);
        inv.settings.recursive = true;
        let r = run(root, &mut inv);
        assert_eq!(inv.assets.len(), 2);
        assert_eq!(r.skipped_inventories, vec!["other".to_string()]);
    }

    #[test]
    fn unicode_names_and_unviewable_formats() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        put(root, "수지의 사진 ’01.jpg", b"k");
        put(root, "phone.heic", b"h");
        let mut inv = Inventory::new("t");
        let r = run(root, &mut inv);
        assert!(inv.find("수지의 사진 ’01.jpg").is_some());
        assert_eq!(r.not_viewable, vec!["phone.heic".to_string()]);
    }

    #[test]
    fn preview_writes_and_hashes_nothing() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "a.jpg", b"a");
        let r = preview(d.path(), None, false, EXTS);
        assert_eq!((r.files, r.new.len(), r.hashed), (1, 1, 0));
        assert!(!d.path().join(".vas").exists());
    }
}
