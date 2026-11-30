//! Review decisions made on the review page, applied in one go.
//!
//! A decision says, for one asset and one key (`profile.field`, or a profile id for whether it
//! applies), that the current value is `correct`, `incorrect` (optionally with the right value),
//! `unsure`, or — for fields a person fills — `set` to a value. Applying them uses the same rules
//! as `vas review`: every decision locks the value against later analysis.
//!
//! The whole file is checked first and applied all or nothing. Importing the same file again
//! changes nothing.

use crate::inventory::{Inventory, Review, Source, State};
use crate::profile::{ProfileSet, CORE};
use crate::review::{self, Action};
use crate::{Error, Issue, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const REVIEW_FORMAT: &str = "vas-review/1";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Correct,
    Incorrect,
    Unsure,
    Set,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ReviewDecision {
    pub asset_id: String,
    pub blake3: String,
    pub key: String,
    pub verdict: Verdict,
    /// The right value, when known (a string, a list, or for a profile key true/false).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    /// `unknown` or `not_applicable` instead of a value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<State>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ReviewFile {
    pub format: String,
    #[serde(default)]
    pub inventory_revision: Option<u64>,
    #[serde(default)]
    pub saved_at: Option<String>,
    pub decisions: Vec<ReviewDecision>,
}

#[derive(Debug, Default, Serialize)]
pub struct ReviewOutcome {
    pub approved: usize,
    pub corrected: usize,
    pub rejected: usize,
    pub set: usize,
    pub unsure: usize,
    pub unchanged: usize,
    pub unsure_items: Vec<(String, String)>,
}

pub fn parse(raw: &[u8]) -> std::result::Result<ReviewFile, Vec<Issue>> {
    if raw.len() > 8 * 1024 * 1024 {
        return Err(vec![Issue::new("too_large", "review file over 8 MB")]);
    }
    let f: ReviewFile = serde_json::from_slice(raw)
        .map_err(|e| vec![Issue::new("malformed_json", format!("line {}, column {}: {e}", e.line(), e.column()))])?;
    if f.format != REVIEW_FORMAT {
        return Err(vec![Issue::new("unsupported_format", format!("format must be `{REVIEW_FORMAT}`"))]);
    }
    Ok(f)
}

fn same_value(a: &Option<Value>, b: &Option<Value>) -> bool {
    a == b
}

/// Applies every decision, or none. Returns the new inventory and what changed.
pub fn apply(inv: &Inventory, profiles: &ProfileSet, file: &ReviewFile, now: &str) -> Result<(Inventory, ReviewOutcome)> {
    let mut work = inv.clone();
    let mut out = ReviewOutcome::default();
    let mut issues = Vec::new();

    for d in &file.decisions {
        let bad = |c: &str, m: String| Issue::new(c, m).asset(&d.asset_id).field(&d.key);
        let Some(a) = work.asset(&d.asset_id) else {
            issues.push(bad("unknown_asset", "not in this inventory".into()));
            continue;
        };
        if a.blake3 != d.blake3 {
            issues.push(bad("hash_mismatch", "the file changed since the review page was made".into()));
            continue;
        }

        // Whether a profile applies.
        if !d.key.contains('.') {
            if profiles.get(&d.key).is_none() || d.key == CORE {
                issues.push(bad("unknown_field", format!("`{}` is not a profile with a choice", d.key)));
                continue;
            }
            let current = a.applicability.get(&d.key).cloned();
            let action = match (d.verdict, &d.value) {
                (Verdict::Unsure, _) => {
                    out.unsure += 1;
                    out.unsure_items.push((d.asset_id.clone(), d.key.clone()));
                    continue;
                }
                (Verdict::Correct, _) => match &current {
                    Some(c) if c.locked() => {
                        out.unchanged += 1;
                        continue;
                    }
                    Some(_) => Action::Approve,
                    None => {
                        issues.push(bad("nothing_to_review", "no decision recorded yet".into()));
                        continue;
                    }
                },
                (_, Some(Value::Bool(b))) => Action::Applies(*b),
                (Verdict::Incorrect, None) => match &current {
                    Some(c) => Action::Applies(!c.applies),
                    None => {
                        issues.push(bad("nothing_to_review", "no decision recorded yet".into()));
                        continue;
                    }
                },
                _ => {
                    issues.push(bad("wrong_type", "a profile decision takes true or false".into()));
                    continue;
                }
            };
            if let (Action::Applies(b), Some(c)) = (&action, &current) {
                if c.locked() && c.applies == *b {
                    out.unchanged += 1;
                    continue;
                }
            }
            match review::review(&mut work, profiles, &d.asset_id, &d.key, &action, now) {
                Ok(_) => match action {
                    Action::Approve => out.approved += 1,
                    _ => out.corrected += 1,
                },
                Err(Error::Invalid(mut i)) => issues.append(&mut i),
                Err(e) => issues.push(bad("invalid", e.to_string())),
            }
            continue;
        }

        let Some((_, f)) = profiles.field(&d.key) else {
            issues.push(bad("unknown_field", format!("`{}` is not in the profiles", d.key)));
            continue;
        };
        let current = a.fields.get(&d.key).map(|e| e.current.clone());
        let wanted = match (&d.state, &d.value) {
            (Some(State::Unknown), _) => Some((State::Unknown, None)),
            (Some(State::NotApplicable), _) => Some((State::NotApplicable, None)),
            (_, Some(v)) => match f.check_value(v) {
                Ok(v) => Some((State::Known, Some(v))),
                Err((c, m)) => {
                    issues.push(bad(&c, m));
                    continue;
                }
            },
            _ => None,
        };
        let action = match d.verdict {
            Verdict::Unsure => {
                out.unsure += 1;
                out.unsure_items.push((d.asset_id.clone(), d.key.clone()));
                continue;
            }
            Verdict::Correct => match &current {
                Some(c) if c.review == Review::Proposed && c.source == Source::Ai => Action::Approve,
                Some(_) => {
                    out.unchanged += 1;
                    continue;
                }
                None => {
                    issues.push(bad("nothing_to_review", "this field has no value to confirm".into()));
                    continue;
                }
            },
            Verdict::Incorrect | Verdict::Set => match wanted {
                Some((st, v)) => {
                    if let Some(c) = &current {
                        if c.source == Source::Human && c.state == st && same_value(&c.value, &v) {
                            out.unchanged += 1;
                            continue;
                        }
                    }
                    match (st, v) {
                        (State::Unknown, _) => Action::Unknown,
                        (State::NotApplicable, _) => Action::NotApplicable,
                        (State::Known, Some(v)) => Action::SetValue(v),
                        (State::Known, None) => unreachable!("known values carry a value"),
                    }
                }
                None if d.verdict == Verdict::Incorrect => match &current {
                    Some(c) if c.review == Review::Proposed && c.source == Source::Ai => Action::Reject,
                    Some(_) => {
                        out.unchanged += 1;
                        continue;
                    }
                    None => {
                        issues.push(bad("nothing_to_review", "this field has no value to reject".into()));
                        continue;
                    }
                },
                None => {
                    issues.push(bad("missing_value", "`set` needs a value or a state".into()));
                    continue;
                }
            },
        };
        let kind = match (&action, d.verdict) {
            (Action::Approve, _) => 0,
            (Action::Reject, _) => 1,
            (_, Verdict::Set) => 2,
            _ => 3,
        };
        match review::review(&mut work, profiles, &d.asset_id, &d.key, &action, now) {
            Ok(_) => match kind {
                0 => out.approved += 1,
                1 => out.rejected += 1,
                2 => out.set += 1,
                _ => out.corrected += 1,
            },
            Err(Error::Invalid(mut i)) => issues.append(&mut i),
            Err(e) => issues.push(bad("invalid", e.to_string())),
        }
    }
    if issues.is_empty() {
        Ok((work, out))
    } else {
        Err(Error::Invalid(issues))
    }
}

/// Everything the review page shows, as one JSON value: profiles with bilingual labels and
/// ordered vocabularies, and per asset its current values, who set them, and other AI answers
/// (from a second run) that differ.
pub fn page_data(inv: &Inventory, profiles: &ProfileSet, folder_name: &str) -> Value {
    use crate::inventory::Presence;
    use crate::profile::{AssignedBy, Cardinality, FieldType, Tier};
    let profiles_json: Vec<Value> = profiles
        .profiles
        .iter()
        .map(|p| {
            let fields: Vec<Value> = p
                .fields
                .iter()
                .map(|f| {
                    serde_json::json!({
                        "key": p.key(&f.id),
                        "label": f.label,
                        "type": if f.kind == FieldType::Text { "text" } else { "enum" },
                        "multi": f.cardinality == Cardinality::Multi,
                        "max_items": f.max_items,
                        "max_len": f.max_len,
                        "lang": f.lang,
                        "tier": if f.tier == Tier::Core { "core" } else { "extended" },
                        "human": f.assigned_by == AssignedBy::Human,
                        "guidance": f.guidance,
                        "values": f.values.iter().filter(|v| !v.deprecated)
                            .map(|v| serde_json::json!({"id": v.id, "label": v.label})).collect::<Vec<_>>(),
                    })
                })
                .collect();
            serde_json::json!({"id": p.id, "version": p.version, "label": p.label, "always": p.always_applies, "fields": fields})
        })
        .collect();
    let assets: Vec<Value> = inv
        .assets
        .iter()
        .filter(|a| a.presence == Presence::Present)
        .filter_map(|a| {
            let path = a.viewable_path()?;
            let fields: serde_json::Map<String, Value> = a
                .fields
                .iter()
                .map(|(k, e)| {
                    let mut alt: Vec<Value> = Vec::new();
                    for r in e.proposals.iter().chain(e.history.iter().rev()) {
                        if r.source == Source::Ai && !r.same_as(&e.current) {
                            let v = serde_json::json!({"state": r.state, "value": r.value, "run": r.run});
                            if !alt.iter().any(|x| x["state"] == v["state"] && x["value"] == v["value"]) {
                                alt.push(v);
                            }
                        }
                    }
                    let c = &e.current;
                    (k.clone(), serde_json::json!({
                        "state": c.state, "value": c.value, "source": c.source, "review": c.review,
                        "run": c.run, "alt": alt,
                    }))
                })
                .collect();
            let applicability: serde_json::Map<String, Value> = a
                .applicability
                .iter()
                .map(|(p, d)| (p.clone(), serde_json::json!({"applies": d.applies, "source": d.source, "review": d.review})))
                .collect();
            Some(serde_json::json!({
                "asset_id": a.asset_id, "blake3": a.blake3, "path": path,
                "applicability": applicability, "fields": fields, "flags": a.flags,
                "error": a.last_error.as_ref().map(|e| format!("{}: {}", e.code, e.message)),
            }))
        })
        .collect();
    serde_json::json!({
        "format": "vas-review-page/1",
        "folder": folder_name,
        "inventory_revision": inv.revision,
        "profiles": profiles_json,
        "assets": assets,
    })
}
