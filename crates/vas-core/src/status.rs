//! Coverage, review state, accuracy and consistency per field.
//!
//! - accuracy: of the AI values a person reviewed, the share they approved (rejected and
//!   corrected values count as wrong).
//! - consistency: of consecutive AI analyses of the same field on the same asset, the share
//!   that gave the same answer (evaluation runs produce these).
//!
//! Both are indicative only on small samples.

use crate::inventory::{Inventory, Presence, Review, Source, State};
use crate::plan::MAX_FAILURES;
use crate::profile::{AssignedBy, ProfileSet, CORE};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Default, Serialize)]
pub struct FieldStatus {
    pub key: String,
    pub human_field: bool,
    pub applicable_assets: usize,
    pub with_value: usize,
    pub known: usize,
    pub unknown: usize,
    pub not_applicable: usize,
    pub proposed: usize,
    pub approved: usize,
    pub edited: usize,
    pub rejected: usize,
    pub held_proposals: usize,
    pub outdated: usize,
    pub accuracy: Option<f64>,
    pub reviewed_ai: usize,
    pub consistency: Option<f64>,
    pub consistency_pairs: usize,
}

#[derive(Debug, Default, Serialize)]
pub struct Status {
    pub revision: u64,
    pub profiles: BTreeMap<String, String>,
    pub assets_present: usize,
    pub assets_absent: usize,
    pub not_viewable: usize,
    pub failing: usize,
    pub applicability: BTreeMap<String, (usize, usize, usize)>,
    pub flags: BTreeMap<String, usize>,
    pub fields: Vec<FieldStatus>,
    pub runs: usize,
    pub last_run: Option<String>,
}

pub fn status(inv: &Inventory, profiles: &ProfileSet) -> Status {
    let mut s = Status { revision: inv.revision, profiles: inv.profiles.clone(), runs: inv.runs.len(), ..Default::default() };
    s.last_run = inv.runs.iter().max_by(|a, b| a.1.applied_at.cmp(&b.1.applied_at)).map(|(k, _)| k.clone());
    let present: Vec<_> = inv.assets.iter().filter(|a| a.presence == Presence::Present).collect();
    s.assets_present = present.len();
    s.assets_absent = inv.assets.len() - present.len();
    s.not_viewable = present.iter().filter(|a| a.viewable_path().is_none()).count();
    // Coverage is measured over what can be analyzed; unviewable files are counted above.
    let present: Vec<_> = present.into_iter().filter(|a| a.viewable_path().is_some()).collect();
    s.failing = present.iter().filter(|a| a.last_error.as_ref().is_some_and(|e| e.count >= MAX_FAILURES)).count();
    for a in &present {
        for f in &a.flags {
            *s.flags.entry(f.code.clone()).or_default() += 1;
        }
    }
    for p in &profiles.profiles {
        if p.id != CORE {
            let mut t = (0, 0, 0);
            for a in &present {
                match a.applicability.get(&p.id) {
                    Some(d) if d.applies => t.0 += 1,
                    Some(_) => t.1 += 1,
                    None => t.2 += 1,
                }
            }
            s.applicability.insert(p.id.clone(), t);
        }
        for f in &p.fields {
            let key = p.key(&f.id);
            let mut fs = FieldStatus { key: key.clone(), human_field: f.assigned_by == AssignedBy::Human, ..Default::default() };
            let (mut agree, mut pairs) = (0usize, 0usize);
            for a in &present {
                let applies = p.id == CORE || a.applicability.get(&p.id).is_none_or(|d| d.applies);
                if applies {
                    fs.applicable_assets += 1;
                }
                let Some(e) = a.fields.get(&key) else { continue };
                fs.with_value += 1;
                match e.current.state {
                    State::Known => fs.known += 1,
                    State::Unknown => fs.unknown += 1,
                    State::NotApplicable => fs.not_applicable += 1,
                }
                match e.current.review {
                    Review::Proposed => fs.proposed += 1,
                    Review::Approved => fs.approved += 1,
                    Review::Edited => fs.edited += 1,
                    Review::Rejected => fs.rejected += 1,
                }
                fs.held_proposals += e.proposals.len();
                if e.current.review == Review::Proposed && e.current.profile_version != p.version {
                    fs.outdated += 1;
                }
                // Accuracy: approved AI values are right; rejected ones, and corrections of an
                // AI value, are wrong.
                let corrected_ai = e.current.review == Review::Edited
                    && e.history.last().is_some_and(|h| h.source == Source::Ai);
                if e.current.source == Source::Ai && e.current.review != Review::Proposed || corrected_ai {
                    fs.reviewed_ai += 1;
                }
                // Consistency over the AI analyses of this field, oldest first.
                let mut ai: Vec<_> = e.history.iter().filter(|h| h.source == Source::Ai).collect();
                ai.extend(e.proposals.iter());
                if e.current.source == Source::Ai {
                    ai.push(&e.current);
                }
                for w in ai.windows(2) {
                    pairs += 1;
                    if w[0].same_as(w[1]) {
                        agree += 1;
                    }
                }
            }
            if fs.reviewed_ai > 0 {
                fs.accuracy = Some(fs.approved as f64 / fs.reviewed_ai as f64);
            }
            if pairs > 0 {
                fs.consistency = Some(agree as f64 / pairs as f64);
                fs.consistency_pairs = pairs;
            }
            s.fields.push(fs);
        }
    }
    s
}
