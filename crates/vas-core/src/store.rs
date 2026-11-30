//! Files under `<folder>/.vas/`: reading, the lock, atomic writes and the log.

use crate::inventory::{Inventory, INVENTORY_FORMAT};
use crate::profile::ProfileSet;
use crate::{io_err, Error, Issue, Result, VAS_DIR};
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub const LOG_FORMAT: &str = "vas-log/1";
const LOG_MAX: usize = 2000;
const STALE_LOCK: Duration = Duration::from_secs(30 * 60);

pub struct Store {
    pub root: PathBuf,
    pub dir: PathBuf,
}

impl Store {
    /// The store of an existing folder. The folder itself must not be inside a `.vas`.
    pub fn open(root: &Path) -> Result<Store> {
        let md = fs::metadata(root).map_err(|e| io_err("cannot open folder", root, e))?;
        if !md.is_dir() {
            return Err(Error::Usage(format!("{} is not a folder", root.display())));
        }
        if root.components().any(|c| c.as_os_str() == VAS_DIR) {
            return Err(Error::Usage("the folder is inside a .vas directory".into()));
        }
        Ok(Store { root: root.to_path_buf(), dir: root.join(VAS_DIR) })
    }

    pub fn inventory_path(&self) -> PathBuf {
        self.dir.join("inventory.json")
    }
    pub fn profiles_path(&self) -> PathBuf {
        self.dir.join("profile.json")
    }
    pub fn log_path(&self) -> PathBuf {
        self.dir.join("analysis_log.json")
    }
    pub fn work_dir(&self) -> PathBuf {
        self.dir.join("work")
    }
    pub fn lock_path(&self) -> PathBuf {
        self.dir.join("lock")
    }

    pub fn initialized(&self) -> bool {
        self.inventory_path().is_file() && self.profiles_path().is_file()
    }

    fn require(&self) -> Result<()> {
        if self.initialized() {
            Ok(())
        } else {
            Err(Error::Usage(format!(
                "{} has no inventory yet; run `vas init` first",
                self.root.display()
            )))
        }
    }

    pub fn load_inventory(&self) -> Result<Inventory> {
        self.require()?;
        let p = self.inventory_path();
        let text = fs::read_to_string(&p).map_err(|e| io_err("cannot read", &p, e))?;
        let inv: Inventory = serde_json::from_str(&text).map_err(|e| {
            Error::Invalid(vec![Issue::new("malformed_inventory", format!("inventory.json: {e}"))])
        })?;
        if inv.format != INVENTORY_FORMAT {
            return Err(Error::Invalid(vec![Issue::new(
                "unsupported_format",
                format!("inventory.json is `{}`; this tool reads `{INVENTORY_FORMAT}`", inv.format),
            )]));
        }
        Ok(inv)
    }

    pub fn load_profiles(&self) -> Result<ProfileSet> {
        self.require()?;
        let p = self.profiles_path();
        let text = fs::read_to_string(&p).map_err(|e| io_err("cannot read", &p, e))?;
        let set: ProfileSet = serde_json::from_str(&text).map_err(|e| {
            Error::Invalid(vec![Issue::new("malformed_profile", format!("profile.json: {e}"))])
        })?;
        let issues = set.validate();
        if !issues.is_empty() {
            return Err(Error::Invalid(issues));
        }
        Ok(set)
    }

    fn disk_revision(&self) -> Result<Option<u64>> {
        let p = self.inventory_path();
        if !p.exists() {
            return Ok(None);
        }
        let text = fs::read_to_string(&p).map_err(|e| io_err("cannot read", &p, e))?;
        let v: Value = serde_json::from_str(&text)
            .map_err(|e| Error::Conflict(format!("inventory.json is unreadable ({e}); not overwriting it")))?;
        Ok(v.get("revision").and_then(Value::as_u64))
    }

    /// Writes the inventory as revision `read_revision + 1`, refusing if the file on disk is
    /// no longer at `read_revision` (another writer got there first).
    pub fn save_inventory(&self, inv: &mut Inventory, read_revision: u64, now: &str) -> Result<()> {
        let disk = self.disk_revision()?;
        if disk.unwrap_or(0) != read_revision {
            return Err(Error::Conflict(format!(
                "inventory.json changed while this command ran (revision {} on disk, {read_revision} read); nothing was written — run the command again",
                disk.unwrap_or(0)
            )));
        }
        inv.revision = read_revision + 1;
        inv.updated_at = now.into();
        let bytes = serde_json::to_vec_pretty(inv).map_err(|e| Error::Io(e.to_string()))?;
        write_atomic(&self.inventory_path(), &bytes)
    }

    pub fn save_profiles(&self, set: &ProfileSet) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(set).map_err(|e| Error::Io(e.to_string()))?;
        write_atomic(&self.profiles_path(), &bytes)
    }

    /// Adds an entry to `analysis_log.json` (oldest entries dropped past 2000).
    pub fn append_log(&self, mut entry: Value) -> Result<()> {
        let p = self.log_path();
        let mut log = match fs::read_to_string(&p) {
            Ok(t) => serde_json::from_str::<Value>(&t).unwrap_or_else(|_| json!({})),
            Err(_) => json!({}),
        };
        if !log.get("entries").is_some_and(Value::is_array) {
            log = json!({ "format": LOG_FORMAT, "entries": [] });
        }
        if entry.get("at").is_none() {
            entry["at"] = json!(crate::now());
        }
        let entries = log["entries"].as_array_mut().expect("array");
        entries.push(entry);
        if entries.len() > LOG_MAX {
            let extra = entries.len() - LOG_MAX;
            entries.drain(..extra);
        }
        let bytes = serde_json::to_vec_pretty(&log).map_err(|e| Error::Io(e.to_string()))?;
        write_atomic(&p, &bytes)
    }

    pub fn ensure_dirs(&self) -> Result<()> {
        fs::create_dir_all(self.work_dir()).map_err(|e| io_err("cannot create", &self.work_dir(), e))
    }

    /// Takes the inventory lock; it is released when the guard is dropped.
    pub fn lock(&self) -> Result<LockGuard> {
        fs::create_dir_all(&self.dir).map_err(|e| io_err("cannot create", &self.dir, e))?;
        let p = self.lock_path();
        match fs::OpenOptions::new().write(true).create_new(true).open(&p) {
            Ok(mut f) => {
                let body = json!({ "pid": std::process::id(), "at": crate::now(), "tool": "vas" });
                let _ = f.write_all(body.to_string().as_bytes());
                Ok(LockGuard { path: p })
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let age = fs::metadata(&p)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| SystemTime::now().duration_since(t).ok())
                    .unwrap_or_default();
                let holder = fs::read_to_string(&p).unwrap_or_default();
                let hint = if age > STALE_LOCK {
                    " It is over 30 minutes old: if no vas or Media Organizer process is working on this folder, run `vas unlock`."
                } else {
                    " Wait for the other process to finish."
                };
                Err(Error::Busy(format!("the inventory is locked by another process ({holder}).{hint}")))
            }
            Err(e) => Err(io_err("cannot create lock", &p, e)),
        }
    }

    pub fn unlock(&self) -> Result<bool> {
        match fs::remove_file(self.lock_path()) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(io_err("cannot remove lock", &self.lock_path(), e)),
        }
    }
}

pub struct LockGuard {
    path: PathBuf,
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Writes a temporary file beside `path`, flushes it to disk and renames it over `path`, so
/// a reader sees either the old file or the new one, never half of one. Retries briefly when
/// another program (an antivirus, a sync client) holds the file open.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = path.with_file_name(format!(".{name}.tmp-{}", std::process::id()));
    {
        let mut f = fs::File::create(&tmp).map_err(|e| io_err("cannot write", &tmp, e))?;
        f.write_all(bytes).map_err(|e| io_err("cannot write", &tmp, e))?;
        f.sync_all().map_err(|e| io_err("cannot flush", &tmp, e))?;
    }
    let mut last = None;
    for attempt in 0..20 {
        match fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last = Some(e);
                std::thread::sleep(Duration::from_millis(50 * (attempt + 1)));
            }
        }
    }
    let _ = fs::remove_file(&tmp);
    Err(io_err("cannot replace", path, last.expect("an error")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_is_exclusive_and_released() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(d.path()).unwrap();
        let g = s.lock().unwrap();
        assert!(matches!(s.lock(), Err(Error::Busy(_))));
        drop(g);
        assert!(s.lock().is_ok());
    }

    #[test]
    fn stale_revision_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(d.path()).unwrap();
        fs::create_dir_all(&s.dir).unwrap();
        let mut inv = Inventory::new("t");
        s.save_inventory(&mut inv, 0, "t").unwrap();
        assert_eq!(inv.revision, 1);
        let mut other = inv.clone();
        s.save_inventory(&mut inv, 1, "t").unwrap();
        assert!(matches!(s.save_inventory(&mut other, 1, "t"), Err(Error::Conflict(_))));
    }

    #[test]
    fn log_keeps_appending() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(d.path()).unwrap();
        fs::create_dir_all(&s.dir).unwrap();
        s.append_log(json!({"kind": "a"})).unwrap();
        s.append_log(json!({"kind": "b"})).unwrap();
        let v: Value = serde_json::from_str(&fs::read_to_string(s.log_path()).unwrap()).unwrap();
        assert_eq!(v["entries"].as_array().unwrap().len(), 2);
        assert_eq!(v["format"], LOG_FORMAT);
    }

    #[test]
    fn refuses_a_folder_inside_vas() {
        let d = tempfile::tempdir().unwrap();
        let inner = d.path().join(".vas").join("x");
        fs::create_dir_all(&inner).unwrap();
        assert!(matches!(Store::open(&inner), Err(Error::Usage(_))));
    }
}
