//! Validating a classifier's result batch and merging it into the inventory.
//!
//! A batch is applied completely or not at all. It is refused when anything in it breaks a
//! rule: an asset or field that was not requested, bytes that changed since the batch was
//! planned, a value outside the vocabulary, a profile version that moved, a malformed file.
//! Every problem is reported at once.
//!
//! Re-applying the same result file is a harmless no-op. A different result under a batch id
//! that was already applied is a conflict and is refused.
//!
//! Merge rules, per field:
//! - no value yet                      → the AI value becomes current (`proposed`)
//! - current value unreviewed          → replaced; the old one goes to `history`
//! - current value reviewed by a person → never changed; a differing AI value is held in
//!   `proposals`

use crate::inventory::{
    Asset, Decision, FieldEntry, Flag, Inventory, LastError, Review, Run, Source, State, ValueRecord,
    HISTORY_MAX, PROPOSALS_MAX,
};
use crate::plan::Request;
use crate::profile::{AssignedBy, ProfileSet, CORE};
use crate::Issue;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const RESULT_FORMAT: &str = "vas-result/1";
pub const MAX_RESULT_BYTES: usize = 4 * 1024 * 1024;

pub const FLAG_CODES: &[&str] =
    &["ambiguous", "multi_panel", "multiple_subjects", "low_quality", "text_in_image", "sensitive_content", "other"];
pub const ERROR_CODES: &[&str] = &["unreadable", "not_viewed", "too_large", "unsupported_format", "other"];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ItemStatus {
    Ok,
    Failed,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Applicability {
    Applicable,
    NotApplicable,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ResultValue {
    /// Defaults to `known` when a value is given.
    #[serde(default)]
    pub state: Option<State>,
    #[serde(default)]
    pub value: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ResultFlag {
    pub code: String,
    #[serde(default)]
    pub field: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ItemError {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ResultItem {
    pub asset_id: String,
    pub blake3: String,
    pub status: ItemStatus,
    #[serde(default)]
    pub profiles: BTreeMap<String, Applicability>,
    #[serde(default)]
    pub values: BTreeMap<String, ResultValue>,
    #[serde(default)]
    pub flags: Vec<ResultFlag>,
    #[serde(default)]
    pub error: Option<ItemError>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ResultBatch {
    pub format: String,
    pub batch_id: String,
    /// Who did the analysis, e.g. `claude_code`.
    pub provider: String,
    /// The exact model id, when the provider knows it.
    #[serde(default)]
    pub model: Option<String>,
    /// Version of the classification instructions used (the Skill's prompt version).
    pub prompt_version: String,
    pub items: Vec<ResultItem>,
}

/// Parses a result file. Returns the batch and its digest.
pub fn parse(raw: &[u8]) -> Result<(ResultBatch, String), Vec<Issue>> {
    if raw.len() > MAX_RESULT_BYTES {
        return Err(vec![Issue::new(
            "too_large",
            format!("result is {} bytes; at most {MAX_RESULT_BYTES}", raw.len()),
        )]);
    }
    let batch: ResultBatch = serde_json::from_slice(raw).map_err(|e| {
        vec![Issue::new("malformed_json", format!("line {}, column {}: {e}", e.line(), e.column()))]
    })?;
    if batch.format != RESULT_FORMAT {
        return Err(vec![Issue::new("unsupported_format", format!("format must be `{RESULT_FORMAT}`"))]);
    }
    let canonical = serde_json::to_vec(&batch).expect("serializable");
    let digest = blake3::hash(&canonical).to_hex()[..32].to_string();
    Ok((batch, digest))
}

/// What re-applying a batch id means.
pub enum Seen {
    New,
    SameContent,
    DifferentContent,
}

pub fn seen(inv: &Inventory, batch: &ResultBatch, digest: &str) -> Seen {
    match inv.runs.get(&batch.batch_id) {
        None => Seen::New,
        Some(r) if r.digest == digest => Seen::SameContent,
        Some(_) => Seen::DifferentContent,
    }
}

/// Every rule a batch must pass. `verify` re-hashes the file at a relative path.
pub fn validate(
    inv: &Inventory,
    profiles: &ProfileSet,
    req: &Request,
    batch: &ResultBatch,
    verify: &dyn Fn(&str) -> Result<String, String>,
) -> Vec<Issue> {
    let mut out = Vec::new();
    if batch.batch_id != req.batch_id {
        out.push(Issue::new("batch_mismatch", "batch_id does not match the request"));
    }
    if req.profiles != profiles.versions() {
        out.push(Issue::new(
            "stale_profile",
            "the profiles changed after this batch was planned; plan a new batch",
        ));
    }
    if batch.provider.trim().is_empty() || batch.prompt_version.trim().is_empty() {
        out.push(Issue::new("missing_provenance", "provider and prompt_version are required"));
    }
    let requested: BTreeMap<&str, _> = req.items.iter().map(|i| (i.asset_id.as_str(), i)).collect();
    let mut answered = BTreeSet::new();

    for item in &batch.items {
        let id = item.asset_id.as_str();
        let bad = |code: &str, m: String| Issue::new(code, m).asset(id);
        let Some(ri) = requested.get(id) else {
            out.push(bad("unrequested_asset", "this asset is not in the batch".into()));
            continue;
        };
        if !answered.insert(id) {
            out.push(bad("duplicate_item", "answered twice".into()));
            continue;
        }
        if item.blake3.to_ascii_lowercase() != ri.blake3 {
            out.push(bad("hash_mismatch", "blake3 does not match the request".into()));
            continue;
        }
        match inv.asset(id) {
            Some(a) if a.blake3 == ri.blake3 => {}
            _ => {
                out.push(bad("unknown_asset", "the inventory no longer has this asset".into()));
                continue;
            }
        }
        match verify(&ri.path) {
            Ok(h) if h.eq_ignore_ascii_case(&ri.blake3) => {}
            Ok(_) => out.push(bad("content_changed", format!("{} changed since the batch was planned", ri.path))),
            Err(e) => out.push(bad("file_missing", format!("{}: {e}", ri.path))),
        }

        for f in &item.flags {
            if !FLAG_CODES.contains(&f.code.as_str()) {
                out.push(bad("invalid_flag", format!("flag `{}`; one of: {}", f.code, FLAG_CODES.join(", "))));
            }
            if let Some(k) = &f.field {
                if profiles.field(k).is_none() {
                    out.push(bad("unknown_field", format!("flag refers to `{k}`")).field(k));
                }
            }
            if f.note.as_ref().is_some_and(|n| n.chars().count() > 300) {
                out.push(bad("too_long", "flag note over 300 characters".into()));
            }
        }

        match item.status {
            ItemStatus::Failed => {
                match &item.error {
                    Some(e) if ERROR_CODES.contains(&e.code.as_str()) => {}
                    Some(e) => out.push(bad(
                        "invalid_error_code",
                        format!("error `{}`; one of: {}", e.code, ERROR_CODES.join(", ")),
                    )),
                    None => out.push(bad("missing_error", "a failed item needs an error".into())),
                }
                if !item.values.is_empty() || !item.profiles.is_empty() {
                    out.push(bad("values_on_failure", "a failed item carries no values".into()));
                }
                continue;
            }
            ItemStatus::Ok => {
                if item.error.is_some() {
                    out.push(bad("error_on_success", "an ok item carries no error".into()));
                }
            }
        }

        let decide: BTreeSet<&str> = ri.decide_profiles.iter().map(String::as_str).collect();
        for p in item.profiles.keys() {
            if !decide.contains(p.as_str()) {
                out.push(bad("unrequested_profile", format!("applicability of `{p}` was not asked")));
            }
        }
        for p in &decide {
            if !item.profiles.contains_key(*p) {
                out.push(bad("missing_applicability", format!("say whether `{p}` applies")));
            }
        }
        let wanted: BTreeSet<&str> = ri.fields.iter().map(String::as_str).collect();
        for (k, rv) in &item.values {
            let fb = |code: &str, m: String| Issue::new(code, m).asset(id).field(k);
            let Some((p, f)) = profiles.field(k) else {
                out.push(fb("unknown_field", format!("`{k}` is not a field of the pinned profiles")));
                continue;
            };
            if f.assigned_by == AssignedBy::Human {
                out.push(fb("human_field", format!("`{k}` is filled by a person, never by analysis")));
                continue;
            }
            if !wanted.contains(k.as_str()) {
                out.push(fb("unrequested_field", format!("`{k}` was not requested for this asset")));
                continue;
            }
            if item.profiles.get(&p.id) == Some(&Applicability::NotApplicable) {
                out.push(fb("not_applicable_profile", format!("`{}` was answered not_applicable", p.id)));
                continue;
            }
            let state = rv.state.unwrap_or(if rv.value.is_some() { State::Known } else { State::Unknown });
            match (state, &rv.value) {
                (State::Known, None) | (State::Known, Some(Value::Null)) => {
                    out.push(fb("missing_value", "state `known` needs a value".into()))
                }
                (State::Known, Some(v)) => {
                    if let Err((code, m)) = f.check_value(v) {
                        out.push(fb(&code, m));
                    }
                }
                (_, Some(v)) if !v.is_null() => {
                    out.push(fb("value_with_state", "`unknown` and `not_applicable` carry no value".into()))
                }
                _ if rv.state.is_none() => out.push(fb("missing_state", "give a value or a state".into())),
                _ => {}
            }
        }
    }
    for ri in &req.items {
        if !answered.contains(ri.asset_id.as_str()) && !out.iter().any(|i| i.asset_id.as_deref() == Some(&ri.asset_id)) {
            out.push(
                Issue::new("missing_item", format!("{} has no result; answer it or report it as failed", ri.path))
                    .asset(&ri.asset_id),
            );
        }
    }
    out
}

#[derive(Debug, Default, Serialize)]
pub struct ApplyOutcome {
    pub batch_id: String,
    pub items_ok: usize,
    pub items_failed: usize,
    /// First value for a field.
    pub set: usize,
    /// An unreviewed value replaced by a different one.
    pub replaced: usize,
    /// The same value again (recorded as a fresh analysis).
    pub unchanged: usize,
    /// A reviewed value the AI agreed with.
    pub confirmed: usize,
    /// A reviewed value the AI disagreed with: held as a proposal, not applied.
    pub held: usize,
    /// Requested but not returned; asked again next time.
    pub not_processed: usize,
    pub applicability_set: usize,
    pub applicability_held: usize,
    pub failures: Vec<ItemError>,
}

fn push_bounded(v: &mut Vec<ValueRecord>, r: ValueRecord, max: usize) {
    v.push(r);
    if v.len() > max {
        let extra = v.len() - max;
        v.drain(..extra);
    }
}

/// Merges a batch that passed [`validate`]. Never changes a value a person reviewed.
pub fn merge(
    inv: &mut Inventory,
    profiles: &ProfileSet,
    req: &Request,
    batch: &ResultBatch,
    digest: &str,
    now: &str,
) -> ApplyOutcome {
    let mut o = ApplyOutcome { batch_id: batch.batch_id.clone(), ..Default::default() };
    let run = batch.batch_id.clone();
    let versions = profiles.versions();
    let requested: BTreeMap<&str, _> = req.items.iter().map(|i| (i.asset_id.as_str(), i)).collect();

    for item in &batch.items {
        let ri = requested[item.asset_id.as_str()];
        let asset: &mut Asset = inv.asset_mut(&item.asset_id).expect("validated");
        if item.status == ItemStatus::Failed {
            let e = item.error.clone().expect("validated");
            let count = asset.last_error.as_ref().map_or(0, |l| l.count) + 1;
            asset.last_error =
                Some(LastError { code: e.code.clone(), message: e.message.clone(), run: run.clone(), at: now.into(), count });
            o.items_failed += 1;
            o.failures.push(ItemError { code: e.code, message: format!("{}: {}", ri.path, e.message) });
            continue;
        }
        o.items_ok += 1;
        asset.last_error = None;

        for (p, ans) in &item.profiles {
            let applies = *ans == Applicability::Applicable;
            match asset.applicability.get(p) {
                Some(d) if d.locked() => {
                    if d.applies != applies {
                        o.applicability_held += 1;
                    }
                }
                _ => {
                    asset.applicability.insert(
                        p.clone(),
                        Decision { applies, source: Source::Ai, review: Review::Proposed, run: Some(run.clone()), at: now.into() },
                    );
                    o.applicability_set += 1;
                    if !applies {
                        let prefix = format!("{p}.");
                        asset.fields.retain(|k, e| !k.starts_with(&prefix) || e.current.locked());
                    }
                }
            }
        }

        let mut analyzed = BTreeSet::new();
        for (k, rv) in &item.values {
            let (p, f) = profiles.field(k).expect("validated");
            let state = rv.state.unwrap_or(if rv.value.is_some() { State::Known } else { State::Unknown });
            let value = match state {
                State::Known => Some(f.check_value(rv.value.as_ref().expect("validated")).expect("validated")),
                _ => None,
            };
            let rec = ValueRecord {
                state,
                value,
                source: Source::Ai,
                review: Review::Proposed,
                profile_version: versions[&p.id].clone(),
                run: Some(run.clone()),
                at: now.into(),
            };
            analyzed.insert(k.clone());
            match asset.fields.get_mut(k) {
                None => {
                    asset.fields.insert(k.clone(), FieldEntry { current: rec, proposals: vec![], history: vec![] });
                    o.set += 1;
                }
                Some(e) if e.current.locked() => {
                    if e.current.same_as(&rec) {
                        o.confirmed += 1;
                    } else {
                        if !e.proposals.iter().any(|x| x.same_as(&rec)) {
                            push_bounded(&mut e.proposals, rec, PROPOSALS_MAX);
                        }
                        o.held += 1;
                    }
                }
                Some(e) => {
                    if e.current.same_as(&rec) {
                        o.unchanged += 1;
                    } else {
                        o.replaced += 1;
                    }
                    let old = std::mem::replace(&mut e.current, rec);
                    push_bounded(&mut e.history, old, HISTORY_MAX);
                }
            }
        }
        for k in &ri.fields {
            let p = k.split_once('.').map(|x| x.0).unwrap_or("");
            let skipped_profile = item.profiles.get(p) == Some(&Applicability::NotApplicable);
            if !item.values.contains_key(k) && !skipped_profile {
                o.not_processed += 1;
            }
        }

        // Flags describe one analysis: those about re-analyzed fields are replaced, and
        // general flags are replaced whenever core fields were analyzed again.
        let core_again = analyzed.iter().any(|k| k.starts_with(&format!("{CORE}.")));
        asset.flags.retain(|f| match &f.field {
            Some(k) => !analyzed.contains(k),
            None => !core_again,
        });
        for f in &item.flags {
            let flag = Flag { code: f.code.clone(), field: f.field.clone(), note: f.note.clone(), run: Some(run.clone()) };
            if !asset.flags.iter().any(|x| x.code == flag.code && x.field == flag.field) {
                asset.flags.push(flag);
            }
        }
    }

    inv.runs.insert(
        run,
        Run {
            provider: batch.provider.clone(),
            model: batch.model.clone(),
            prompt_version: batch.prompt_version.clone(),
            profiles: versions,
            applied_at: now.into(),
            digest: digest.into(),
            items: batch.items.len(),
            evaluation: req.evaluation,
        },
    );
    o
}
