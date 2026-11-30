//! The inventory: one record per asset (distinct content), keyed by the full BLAKE3.
//!
//! Who owns a value is decided by its review state:
//! - `proposed` (AI, unreviewed): owned by the inventory; a later analysis may replace it.
//! - `approved`, `edited`, `rejected`: a person decided. Locked: no analysis changes it;
//!   a differing AI result is kept beside it in `proposals` for the person to look at.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const INVENTORY_FORMAT: &str = "vas-inventory/1";
/// Superseded AI values kept per field (for consistency checks and undo by hand).
pub const HISTORY_MAX: usize = 10;
/// Differing AI values held beside a locked value.
pub const PROPOSALS_MAX: usize = 10;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Known,
    Unknown,
    NotApplicable,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Ai,
    Human,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Review {
    /// An AI value nobody has looked at.
    Proposed,
    /// A person confirmed the AI value.
    Approved,
    /// A person entered or corrected the value.
    Edited,
    /// A person marked the AI value wrong without giving the right one.
    Rejected,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ValueRecord {
    pub state: State,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    pub source: Source,
    pub review: Review,
    /// Version of the profile the value was made under.
    pub profile_version: String,
    /// The analysis batch that produced it (see `Inventory::runs`); none for human entries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    pub at: String,
}

impl ValueRecord {
    pub fn locked(&self) -> bool {
        self.review != Review::Proposed
    }
    pub fn same_as(&self, other: &ValueRecord) -> bool {
        self.state == other.state && self.value == other.value
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FieldEntry {
    pub current: ValueRecord,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proposals: Vec<ValueRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<ValueRecord>,
}

/// Whether a profile applies to an asset.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    pub applies: bool,
    pub source: Source,
    pub review: Review,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    pub at: String,
}

impl Decision {
    pub fn locked(&self) -> bool {
        self.review != Review::Proposed
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Presence {
    Present,
    /// No file with these bytes is in the folder now. Metadata is kept.
    Absent,
}

/// Where the content is, relative to the folder, with `/` separators. A hint for finding
/// the file, never its identity.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Location {
    pub path: String,
    pub size: u64,
    /// Modification time, nanoseconds since 1970 (lets a rescan skip unchanged files).
    pub mtime_ns: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Flag {
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct LastError {
    pub code: String,
    pub message: String,
    pub run: String,
    pub at: String,
    /// Failures in a row; analysis stops retrying at 2 unless asked to.
    pub count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Asset {
    pub asset_id: String,
    pub blake3: String,
    pub bytes: u64,
    pub media_type: String,
    pub presence: Presence,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locations: Vec<Location>,
    /// Where it was last seen, kept when the asset becomes absent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub last_paths: Vec<String>,
    /// The asset whose path this content replaced (file edited in place). Its metadata is
    /// not inherited; this only lets a person carry it over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes: Option<String>,
    pub first_seen: String,
    pub last_seen: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub applicability: BTreeMap<String, Decision>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, FieldEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flags: Vec<Flag>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<LastError>,
}

impl Asset {
    /// The first location Claude Code can view, if any.
    pub fn viewable_path(&self) -> Option<&str> {
        self.locations.iter().map(|l| l.path.as_str()).find(|p| crate::is_viewable(p))
    }
    pub fn sort_key(&self) -> &str {
        self.locations
            .first()
            .map(|l| l.path.as_str())
            .or(self.last_paths.first().map(|s| s.as_str()))
            .unwrap_or(&self.asset_id)
    }
}

/// Provenance of one analysis batch.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Run {
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub prompt_version: String,
    pub profiles: BTreeMap<String, String>,
    pub applied_at: String,
    /// Digest of the applied result; re-applying the same file is a no-op, a different file
    /// under the same batch id is refused.
    pub digest: String,
    pub items: usize,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub evaluation: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    #[serde(default)]
    pub recursive: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Inventory {
    pub format: String,
    /// Raised by one on every write. A writer that finds a different revision on disk than
    /// the one it read refuses to write.
    pub revision: u64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub settings: Settings,
    /// Profile id → pinned version.
    pub profiles: BTreeMap<String, String>,
    #[serde(default)]
    pub runs: BTreeMap<String, Run>,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

impl Inventory {
    pub fn new(now: &str) -> Inventory {
        Inventory {
            format: INVENTORY_FORMAT.into(),
            revision: 0,
            created_at: now.into(),
            updated_at: now.into(),
            settings: Settings::default(),
            profiles: BTreeMap::new(),
            runs: BTreeMap::new(),
            assets: Vec::new(),
        }
    }

    pub fn asset(&self, id: &str) -> Option<&Asset> {
        self.assets.iter().find(|a| a.asset_id == id)
    }

    pub fn asset_mut(&mut self, id: &str) -> Option<&mut Asset> {
        self.assets.iter_mut().find(|a| a.asset_id == id)
    }

    /// Every structural rule, checked across the whole inventory. Values stored under a value
    /// that was later deprecated stay valid.
    pub fn check(&self, profiles: &crate::profile::ProfileSet) -> Vec<crate::Issue> {
        use crate::Issue;
        let mut out = Vec::new();
        if self.profiles != profiles.versions() {
            out.push(Issue::new("profile_mismatch", "inventory.json and profile.json pin different profile versions"));
        }
        let mut ids = std::collections::BTreeSet::new();
        let mut hashes = std::collections::BTreeSet::new();
        let mut paths = std::collections::BTreeSet::new();
        for a in &self.assets {
            let id = a.asset_id.as_str();
            let bad = |c: &str, m: String| Issue::new(c, m).asset(id);
            if !ids.insert(id) {
                out.push(bad("duplicate_asset", "asset id used twice".into()));
            }
            if a.blake3.len() != 64 || !a.blake3.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) {
                out.push(bad("bad_hash", "blake3 must be 64 lower-case hex characters".into()));
            }
            if !hashes.insert(a.blake3.as_str()) {
                out.push(bad("duplicate_content", "two assets have the same blake3".into()));
            }
            match a.presence {
                Presence::Present if a.locations.is_empty() => out.push(bad("bad_presence", "present but no location".into())),
                Presence::Absent if !a.locations.is_empty() => out.push(bad("bad_presence", "absent but has locations".into())),
                _ => {}
            }
            for l in &a.locations {
                let p = l.path.as_str();
                let unsafe_path = p.is_empty()
                    || p.starts_with('/')
                    || p.contains('\\')
                    || p.split('/').any(|s| s.is_empty() || s == "." || s == ".." || s == crate::VAS_DIR);
                if unsafe_path {
                    out.push(bad("bad_path", format!("`{p}` is not a clean relative path")));
                }
                if !paths.insert(p) {
                    out.push(bad("duplicate_path", format!("`{p}` belongs to two assets")));
                }
            }
            for (k, e) in &a.fields {
                let fb = |c: &str, m: String| Issue::new(c, m).asset(id).field(k);
                let Some((_, f)) = profiles.field(k) else {
                    out.push(fb("unknown_field", format!("`{k}` is not in the pinned profiles")));
                    continue;
                };
                for r in std::iter::once(&e.current).chain(&e.proposals).chain(&e.history) {
                    match (r.state, &r.value) {
                        (State::Known, Some(v)) => {
                            if let Err((code, m)) = f.check_value(v) {
                                if code != "deprecated_value" {
                                    out.push(fb(&code, m));
                                }
                            }
                        }
                        (State::Known, None) => out.push(fb("missing_value", "known without a value".into())),
                        (_, Some(_)) => out.push(fb("value_with_state", "unknown / not_applicable with a value".into())),
                        _ => {}
                    }
                    if r.source == Source::Ai && r.run.as_ref().is_none_or(|run| !self.runs.contains_key(run)) {
                        out.push(fb("unknown_run", "AI value without a recorded run".into()));
                    }
                }
            }
        }
        out
    }

    /// An asset by id, by relative path (either slash), or by a unique BLAKE3 prefix of at
    /// least 8 characters.
    pub fn find(&self, target: &str) -> Option<&Asset> {
        let t = target.replace('\\', "/");
        let t = t.trim_start_matches("./");
        self.asset(t)
            .or_else(|| self.assets.iter().find(|a| a.locations.iter().any(|l| l.path == t)))
            .or_else(|| self.assets.iter().find(|a| a.last_paths.iter().any(|p| p == t)))
            .or_else(|| {
                if t.len() < 8 {
                    return None;
                }
                let mut m = self.assets.iter().filter(|a| a.blake3.starts_with(t));
                let first = m.next()?;
                m.next().is_none().then_some(first)
            })
    }
}
