//! A person's decision on one value. Any decision locks the value against later analysis.

use crate::inventory::{Decision, FieldEntry, Inventory, Review, Source, State, ValueRecord, HISTORY_MAX};
use crate::profile::{FieldType, ProfileSet, CORE};
use crate::{Error, Issue, Result};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// The AI value is right.
    Approve,
    /// The AI value is wrong (no replacement given).
    Reject,
    /// Set the value (comma-separated for multi-value fields).
    Set(String),
    /// Set an exact value (a string, or a list for multi-value fields).
    SetValue(Value),
    Unknown,
    NotApplicable,
    /// For a profile: it applies / does not apply to this asset.
    Applies(bool),
    /// Accept the held AI proposal number n (1-based) in place of the current value.
    Accept(usize),
}

impl Action {
    pub fn parse(s: &str) -> Result<Action> {
        Ok(match s {
            "approve" => Action::Approve,
            "reject" => Action::Reject,
            "unknown" => Action::Unknown,
            "not_applicable" => Action::NotApplicable,
            "applies" => Action::Applies(true),
            "not_applies" => Action::Applies(false),
            _ => {
                if let Some(v) = s.strip_prefix("set=") {
                    Action::Set(v.to_string())
                } else if let Some(n) = s.strip_prefix("accept=").and_then(|n| n.parse().ok()) {
                    Action::Accept(n)
                } else {
                    return Err(Error::Usage(format!(
                        "unknown action `{s}`: approve | reject | set=<value> | unknown | not_applicable | accept=<n> | applies | not_applies"
                    )));
                }
            }
        })
    }
}

/// Applies a decision; returns a one-line description.
pub fn review(inv: &mut Inventory, profiles: &ProfileSet, target: &str, key: &str, action: &Action, now: &str) -> Result<String> {
    let id = inv.find(target).map(|a| a.asset_id.clone()).ok_or_else(|| {
        Error::Usage(format!("no asset matches `{target}` (use an asset id, a relative path or a hash prefix)"))
    })?;
    let versions = profiles.versions();
    let asset = inv.asset_mut(&id).expect("found");
    let invalid = |code: &str, m: String| Error::Invalid(vec![Issue::new(code, m).asset(&id).field(key)]);

    // Profile applicability.
    if !key.contains('.') {
        let Some(p) = profiles.get(key) else { return Err(Error::Usage(format!("no profile `{key}`"))) };
        if p.id == CORE {
            return Err(Error::Usage("the core profile always applies".into()));
        }
        let applies = match action {
            Action::Applies(b) => *b,
            Action::Approve => match asset.applicability.get(key) {
                Some(d) => d.applies,
                None => return Err(invalid("nothing_to_review", "no decision recorded yet".into())),
            },
            _ => return Err(Error::Usage("for a profile use applies | not_applies | approve".into())),
        };
        let review = if matches!(action, Action::Approve) { Review::Approved } else { Review::Edited };
        asset
            .applicability
            .insert(key.into(), Decision { applies, source: Source::Human, review, run: None, at: now.into() });
        return Ok(format!("{key}: {}", if applies { "applies" } else { "does not apply" }));
    }

    let Some((p, f)) = profiles.field(key) else { return Err(Error::Usage(format!("no field `{key}`"))) };
    let version = versions[&p.id].clone();
    let human = |state: State, value: Option<Value>| ValueRecord {
        state,
        value,
        source: Source::Human,
        review: Review::Edited,
        profile_version: version.clone(),
        run: None,
        at: now.into(),
    };
    let entry = asset.fields.get_mut(key);
    match action {
        Action::Applies(_) => Err(Error::Usage("applies / not_applies is for a profile, not a field".into())),
        Action::Approve | Action::Reject => {
            let Some(e) = entry else { return Err(invalid("nothing_to_review", "this field has no value yet".into())) };
            if e.current.source != Source::Ai || e.current.review != Review::Proposed {
                return Err(invalid("not_a_proposal", "only an unreviewed AI value can be approved or rejected".into()));
            }
            e.current.review = if *action == Action::Approve { Review::Approved } else { Review::Rejected };
            e.current.at = now.into();
            Ok(format!("{key}: {}", if *action == Action::Approve { "approved" } else { "rejected" }))
        }
        Action::Accept(n) => {
            let Some(e) = entry else { return Err(invalid("nothing_to_review", "this field has no value yet".into())) };
            if *n == 0 || *n > e.proposals.len() {
                return Err(invalid("no_such_proposal", format!("there are {} held proposal(s)", e.proposals.len())));
            }
            let mut chosen = e.proposals.remove(n - 1);
            chosen.review = Review::Approved;
            chosen.at = now.into();
            let old = std::mem::replace(&mut e.current, chosen);
            e.history.push(old);
            if e.history.len() > HISTORY_MAX {
                e.history.remove(0);
            }
            Ok(format!("{key}: proposal {n} accepted"))
        }
        Action::Set(_) | Action::SetValue(_) | Action::Unknown | Action::NotApplicable => {
            let rec = match action {
                Action::SetValue(v) => {
                    let v = f.check_value(v).map_err(|(c, m)| invalid(&c, m))?;
                    human(State::Known, Some(v))
                }
                Action::Set(raw) => {
                    let v = match (f.kind, f.cardinality) {
                        (FieldType::Enum, crate::profile::Cardinality::Multi) => {
                            Value::Array(raw.split(',').map(|s| Value::String(s.trim().into())).collect())
                        }
                        _ => Value::String(raw.clone()),
                    };
                    let v = f.check_value(&v).map_err(|(c, m)| invalid(&c, m))?;
                    human(State::Known, Some(v))
                }
                Action::Unknown => human(State::Unknown, None),
                _ => human(State::NotApplicable, None),
            };
            match entry {
                Some(e) => {
                    let old = std::mem::replace(&mut e.current, rec);
                    e.history.push(old);
                    if e.history.len() > HISTORY_MAX {
                        e.history.remove(0);
                    }
                }
                None => {
                    asset.fields.insert(key.into(), FieldEntry { current: rec, proposals: vec![], history: vec![] });
                }
            }
            Ok(format!("{key}: set by hand"))
        }
    }
}
