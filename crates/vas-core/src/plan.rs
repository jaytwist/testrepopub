//! Which assets need which fields: the next batch for the classifier.
//!
//! A field is requested when it has no value, or its unreviewed AI value was made under an
//! older profile version. Values a person reviewed are never requested, except in
//! evaluation mode (`force`), whose results are held as proposals beside them. Fields a
//! person fills (`assigned_by: human`) are never requested.

use crate::inventory::{Inventory, Presence};
use crate::profile::{AssignedBy, ProfileSet, CORE};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const REQUEST_FORMAT: &str = "vas-request/1";
pub const DEFAULT_LIMIT: usize = 8;
/// Failures in a row after which an asset is left out unless `retry_failed`.
pub const MAX_FAILURES: u32 = 2;

#[derive(Debug, Clone, Default)]
pub struct PlanOptions {
    /// `profile.field` keys or whole profile ids; empty means every AI field.
    pub only: Vec<String>,
    pub limit: usize,
    /// Evaluation mode: analyze again even where values exist or were reviewed.
    pub force: bool,
    pub retry_failed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RequestItem {
    pub asset_id: String,
    pub blake3: String,
    /// Relative to the folder.
    pub path: String,
    /// The file to look at.
    pub file: String,
    /// `profile.field` keys to return.
    pub fields: Vec<String>,
    /// Profiles whose applicability must be answered (`applicable` / `not_applicable`).
    #[serde(default)]
    pub decide_profiles: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub format: String,
    pub batch_id: String,
    pub created_at: String,
    pub inventory_revision: u64,
    pub profiles: BTreeMap<String, String>,
    #[serde(default)]
    pub evaluation: bool,
    pub items: Vec<RequestItem>,
}

#[derive(Debug, Default, Serialize)]
pub struct PlanSummary {
    pub assets_needing_work: usize,
    pub field_requests: usize,
    pub per_field: BTreeMap<String, usize>,
    pub undecided_profiles: BTreeMap<String, usize>,
    pub batches_estimate: usize,
    pub not_viewable: usize,
    pub skipped_failed: usize,
    pub absent: usize,
}

/// Checks `--fields` names against the profiles.
pub fn resolve_only(profiles: &ProfileSet, only: &[String]) -> Result<BTreeSet<String>> {
    let mut keys = BTreeSet::new();
    for o in only {
        if let Some(p) = profiles.get(o) {
            for f in &p.fields {
                if f.assigned_by == AssignedBy::Ai {
                    keys.insert(p.key(&f.id));
                }
            }
        } else if let Some((p, f)) = profiles.field(o) {
            if f.assigned_by == AssignedBy::Human {
                return Err(Error::Usage(format!("`{o}` is filled by a person, not analyzed")));
            }
            keys.insert(p.key(&f.id));
        } else {
            return Err(Error::Usage(format!(
                "`{o}` is neither a profile in this inventory nor a profile.field key"
            )));
        }
    }
    Ok(keys)
}

pub fn plan(
    root: &Path,
    inv: &Inventory,
    profiles: &ProfileSet,
    opts: &PlanOptions,
    now: &str,
) -> Result<(Request, PlanSummary)> {
    let only = resolve_only(profiles, &opts.only)?;
    let limit = if opts.limit == 0 { DEFAULT_LIMIT } else { opts.limit };
    let mut sum = PlanSummary::default();
    let mut items = Vec::new();

    let mut assets: Vec<_> = inv.assets.iter().collect();
    assets.sort_by(|a, b| a.sort_key().cmp(b.sort_key()));
    for a in assets {
        if a.presence == Presence::Absent {
            sum.absent += 1;
            continue;
        }
        let Some(path) = a.viewable_path() else {
            sum.not_viewable += 1;
            continue;
        };
        if !opts.retry_failed && a.last_error.as_ref().is_some_and(|e| e.count >= MAX_FAILURES) {
            sum.skipped_failed += 1;
            continue;
        }
        let mut fields = Vec::new();
        let mut decide = Vec::new();
        for p in &profiles.profiles {
            let keys: Vec<String> = p
                .fields
                .iter()
                .filter(|f| f.assigned_by == AssignedBy::Ai)
                .map(|f| p.key(&f.id))
                .filter(|k| only.is_empty() || only.contains(k))
                .collect();
            if keys.is_empty() {
                continue;
            }
            if p.id != CORE {
                match a.applicability.get(&p.id) {
                    None => decide.push(p.id.clone()),
                    Some(d) if opts.force && !d.locked() => decide.push(p.id.clone()),
                    Some(d) if !d.applies => continue,
                    Some(_) => {}
                }
            }
            for k in keys {
                let need = match a.fields.get(&k) {
                    _ if opts.force => true,
                    None => true,
                    Some(e) if e.current.locked() => false,
                    Some(e) => e.current.profile_version != p.version,
                };
                if need {
                    fields.push(k);
                }
            }
        }
        if fields.is_empty() && decide.is_empty() {
            continue;
        }
        sum.assets_needing_work += 1;
        sum.field_requests += fields.len();
        for f in &fields {
            *sum.per_field.entry(f.clone()).or_default() += 1;
        }
        for p in &decide {
            *sum.undecided_profiles.entry(p.clone()).or_default() += 1;
        }
        if items.len() < limit {
            items.push(RequestItem {
                asset_id: a.asset_id.clone(),
                blake3: a.blake3.clone(),
                path: path.to_string(),
                file: root.join(path.replace('/', std::path::MAIN_SEPARATOR_STR)).display().to_string(),
                fields,
                decide_profiles: decide,
            });
        }
    }
    sum.batches_estimate = sum.assets_needing_work.div_ceil(limit);
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%S");
    let short = uuid::Uuid::new_v4().simple().to_string();
    let req = Request {
        format: REQUEST_FORMAT.into(),
        batch_id: format!("b{stamp}-{}", &short[..8]),
        created_at: now.into(),
        inventory_revision: inv.revision,
        profiles: profiles.versions(),
        evaluation: opts.force,
        items,
    };
    Ok((req, sum))
}
