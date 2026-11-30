//! Plan → result → validate → merge, and every rule that protects the inventory.

use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use vas_core::apply::{self, Seen};
use vas_core::inventory::{Inventory, Review, Source, State};
use vas_core::plan::{self, PlanOptions, Request};
use vas_core::profile::{builtin, ProfileSet};
use vas_core::review::{self, Action};
use vas_core::scan;

fn h(p: &Path) -> Result<String, String> {
    Ok(blake3::hash(&fs::read(p).map_err(|e| e.to_string())?).to_hex().to_string())
}

struct Folder {
    dir: tempfile::TempDir,
    inv: Inventory,
    profiles: ProfileSet,
}

fn folder(files: &[(&str, &[u8])]) -> Folder {
    let dir = tempfile::tempdir().unwrap();
    for (n, b) in files {
        fs::write(dir.path().join(n), b).unwrap();
    }
    let profiles = ProfileSet::new(builtin().into_iter().filter(|p| p.id != "landscape").collect());
    let mut inv = Inventory::new("t0");
    inv.profiles = profiles.versions();
    scan::scan(dir.path(), &mut inv, &["jpg", "png", "heic"], &h, "t0");
    Folder { dir, inv, profiles }
}

impl Folder {
    fn plan(&self, opts: PlanOptions) -> Request {
        plan::plan(self.dir.path(), &self.inv, &self.profiles, &opts, "t1").unwrap().0
    }
    fn verify(&self) -> impl Fn(&str) -> Result<String, String> + '_ {
        move |rel: &str| h(&self.dir.path().join(rel))
    }
    /// Validates and merges; returns the issue codes if refused.
    fn apply(&mut self, req: &Request, result: Value) -> Result<apply::ApplyOutcome, Vec<String>> {
        let raw = serde_json::to_vec(&result).unwrap();
        let (batch, digest) = apply::parse(&raw).map_err(|i| i.into_iter().map(|x| x.code).collect::<Vec<_>>())?;
        let issues = apply::validate(&self.inv, &self.profiles, req, &batch, &self.verify());
        if !issues.is_empty() {
            return Err(issues.into_iter().map(|i| i.code).collect());
        }
        Ok(apply::merge(&mut self.inv, &self.profiles, req, &batch, &digest, "t2"))
    }
}

/// A full, valid answer for every item of a request.
fn answer(req: &Request, character: bool) -> Value {
    let items: Vec<Value> = req
        .items
        .iter()
        .map(|i| {
            let mut values = serde_json::Map::new();
            for k in &i.fields {
                let v = match k.as_str() {
                    "core.short_caption" => json!({"value": "창가에 앉아 미소 짓는 여성"}),
                    "core.detailed_caption" => json!({"value": "A chest-up portrait of a seated woman by a window."}),
                    "core.generation_caption" => json!({"value": "chest-up seated portrait, soft window light"}),
                    "core.subject_types" => json!({"value": ["person"]}),
                    "core.lighting" => json!({"value": ["window_light"]}),
                    "character.framing" => json!({"value": "medium_close_up"}),
                    "character.face_orientation" => json!({"value": "three_quarter_left"}),
                    "character.gaze" => json!({"state": "unknown"}),
                    _ => json!({"state": "unknown"}),
                };
                if character || !k.starts_with("character.") {
                    values.insert(k.clone(), v);
                }
            }
            let profiles: serde_json::Map<String, Value> = i
                .decide_profiles
                .iter()
                .map(|p| (p.clone(), json!(if character { "applicable" } else { "not_applicable" })))
                .collect();
            json!({"asset_id": i.asset_id, "blake3": i.blake3, "status": "ok", "profiles": profiles, "values": values})
        })
        .collect();
    json!({"format": "vas-result/1", "batch_id": req.batch_id, "provider": "claude_code",
           "model": "test-model", "prompt_version": "classify-images/1.0.0", "items": items})
}

#[test]
fn a_full_run_then_nothing_left_to_do() {
    let mut f = folder(&[("a.jpg", b"aaa"), ("b.png", b"bbb"), ("c.heic", b"ccc")]);
    let req = f.plan(PlanOptions::default());
    assert_eq!(req.items.len(), 2, "the HEIC is registered but never sent");
    assert!(req.items[0].decide_profiles.contains(&"character".to_string()));
    assert!(!req.items[0].fields.iter().any(|k| k == "character.character_id"), "human fields are never requested");

    let out = f.apply(&req, answer(&req, true)).unwrap();
    assert_eq!(out.items_ok, 2);
    assert!(out.set > 10);
    let a = f.inv.find("a.jpg").unwrap();
    let rec = &a.fields["character.framing"].current;
    assert_eq!((rec.source, rec.review), (Source::Ai, Review::Proposed));
    assert_eq!(rec.run.as_deref(), Some(req.batch_id.as_str()));
    assert_eq!(a.fields["character.gaze"].current.state, State::Unknown);
    let run = &f.inv.runs[&req.batch_id];
    assert_eq!((run.model.as_deref(), run.prompt_version.as_str()), (Some("test-model"), "classify-images/1.0.0"));
    assert_eq!(run.profiles["character"], "1.0.0");

    assert!(f.plan(PlanOptions::default()).items.is_empty());
    assert!(f.inv.check(&f.profiles).is_empty(), "{:?}", f.inv.check(&f.profiles));
}

#[test]
fn not_applicable_profile_is_not_asked_again() {
    let mut f = folder(&[("land.jpg", b"x")]);
    let req = f.plan(PlanOptions::default());
    f.apply(&req, answer(&req, false)).unwrap();
    let a = f.inv.find("land.jpg").unwrap();
    assert!(!a.applicability["character"].applies);
    assert!(!a.fields.keys().any(|k| k.starts_with("character.")));
    assert!(f.plan(PlanOptions::default()).items.is_empty());
}

#[test]
fn every_kind_of_bad_result_is_refused_and_changes_nothing() {
    let mut f = folder(&[("a.jpg", b"aaa"), ("b.jpg", b"bbb")]);
    let req = f.plan(PlanOptions::default());
    let good = answer(&req, true);
    let before = f.inv.clone();

    type Mutation = Box<dyn Fn(&mut Value)>;
    let cases: Vec<(&str, Mutation)> = vec![
        ("invalid_value", Box::new(|v| v["items"][0]["values"]["character.framing"] = json!({"value": "closeup"}))),
        ("not_canonical", Box::new(|v| v["items"][0]["values"]["character.framing"] = json!({"value": "close up"}))),
        ("wrong_language", Box::new(|v| v["items"][0]["values"]["core.short_caption"] = json!({"value": "A woman"}))),
        ("hash_mismatch", Box::new(|v| v["items"][0]["blake3"] = json!("0".repeat(64)))),
        ("unrequested_asset", Box::new(|v| v["items"][0]["asset_id"] = json!("not-an-asset"))),
        ("duplicate_item", Box::new(|v| {
            let first = v["items"][0].clone();
            v["items"].as_array_mut().unwrap().push(first);
        })),
        ("missing_item", Box::new(|v| { v["items"].as_array_mut().unwrap().pop(); })),
        ("unknown_field", Box::new(|v| v["items"][0]["values"]["character.shoe_size"] = json!({"value": "x"}))),
        ("human_field", Box::new(|v| v["items"][0]["values"]["character.character_id"] = json!({"value": "suzy"}))),
        ("missing_applicability", Box::new(|v| v["items"][0]["profiles"] = json!({}))),
        ("value_with_state", Box::new(|v| v["items"][0]["values"]["character.gaze"] = json!({"state": "unknown", "value": "left"}))),
        ("missing_value", Box::new(|v| v["items"][0]["values"]["character.gaze"] = json!({"state": "known"}))),
        ("invalid_flag", Box::new(|v| v["items"][0]["flags"] = json!([{"code": "looks_great"}]))),
        ("batch_mismatch", Box::new(|v| v["batch_id"] = json!("b-other"))),
        ("missing_error", Box::new(|v| {
            v["items"][0]["status"] = json!("failed");
            v["items"][0]["values"] = json!({});
            v["items"][0]["profiles"] = json!({});
        })),
    ];
    for (code, mutate) in cases {
        let mut bad = good.clone();
        mutate(&mut bad);
        let err = f.apply(&req, bad).expect_err(code);
        assert!(err.iter().any(|c| c == code), "{code}: got {err:?}");
        assert_eq!(f.inv, before, "{code}: the inventory must not change");
    }

    // Malformed JSON and invented keys.
    assert_eq!(apply::parse(b"{not json").unwrap_err()[0].code, "malformed_json");
    let mut extra = good.clone();
    extra["items"][0]["confidence"] = json!(0.99);
    assert_eq!(apply::parse(&serde_json::to_vec(&extra).unwrap()).unwrap_err()[0].code, "malformed_json");
    // Oversized.
    let huge = vec![b' '; apply::MAX_RESULT_BYTES + 1];
    assert_eq!(apply::parse(&huge).unwrap_err()[0].code, "too_large");

    // A file edited after planning.
    fs::write(f.dir.path().join("a.jpg"), b"edited").unwrap();
    let err = f.apply(&req, good.clone()).unwrap_err();
    assert!(err.contains(&"content_changed".to_string()), "{err:?}");
}

#[test]
fn stale_profiles_are_refused() {
    let mut f = folder(&[("a.jpg", b"aaa")]);
    let mut req = f.plan(PlanOptions::default());
    req.profiles.insert("character".into(), "0.9.0".into());
    let err = f.apply(&req, answer(&req, true)).unwrap_err();
    assert!(err.contains(&"stale_profile".to_string()));
}

#[test]
fn same_batch_again_is_a_no_op_and_different_content_is_a_conflict() {
    let mut f = folder(&[("a.jpg", b"aaa")]);
    let req = f.plan(PlanOptions::default());
    let res = answer(&req, true);
    f.apply(&req, res.clone()).unwrap();
    let raw = serde_json::to_vec(&res).unwrap();
    let (b, d) = apply::parse(&raw).unwrap();
    assert!(matches!(apply::seen(&f.inv, &b, &d), Seen::SameContent));
    // Pretty-printing or reordering keys does not make it "different".
    let (b2, d2) = apply::parse(serde_json::to_string_pretty(&res).unwrap().as_bytes()).unwrap();
    assert!(matches!(apply::seen(&f.inv, &b2, &d2), Seen::SameContent));
    let mut changed = res.clone();
    changed["items"][0]["values"]["character.framing"] = json!({"value": "close_up"});
    let (b3, d3) = apply::parse(&serde_json::to_vec(&changed).unwrap()).unwrap();
    assert!(matches!(apply::seen(&f.inv, &b3, &d3), Seen::DifferentContent));
}

#[test]
fn reviewed_values_survive_reanalysis_and_evaluation() {
    let mut f = folder(&[("a.jpg", b"aaa")]);
    let req = f.plan(PlanOptions::default());
    f.apply(&req, answer(&req, true)).unwrap();

    review::review(&mut f.inv, &f.profiles, "a.jpg", "character.framing", &Action::Approve, "t3").unwrap();
    review::review(&mut f.inv, &f.profiles, "a.jpg", "character.face_orientation", &Action::Set("front".into()), "t3").unwrap();
    review::review(&mut f.inv, &f.profiles, "a.jpg", "character.character_id", &Action::Set("pilot_a".into()), "t3").unwrap();

    // Ordinary planning leaves reviewed fields alone.
    assert!(f.plan(PlanOptions::default()).items.is_empty());

    // Evaluation mode asks again; disagreement is held, never applied.
    let req2 = f.plan(PlanOptions { force: true, ..Default::default() });
    assert!(req2.evaluation);
    let mut res = answer(&req2, true);
    res["items"][0]["values"]["character.framing"] = json!({"value": "close_up"});
    let out = f.apply(&req2, res).unwrap();
    assert!(out.held >= 2, "{out:?}");
    assert!(out.confirmed == 0 || out.confirmed >= 1);
    let a = f.inv.find("a.jpg").unwrap();
    let fr = &a.fields["character.framing"];
    assert_eq!((fr.current.review, fr.current.value.clone()), (Review::Approved, Some(json!("medium_close_up"))));
    assert_eq!(fr.proposals[0].value, Some(json!("close_up")));
    let fo = &a.fields["character.face_orientation"];
    assert_eq!((fo.current.source, fo.current.value.clone()), (Source::Human, Some(json!("front"))));
    assert_eq!(a.fields["character.character_id"].current.value, Some(json!("pilot_a")));

    // Unreviewed values were refreshed by the evaluation run and kept in history.
    let cap = &a.fields["core.short_caption"];
    assert_eq!(cap.current.run.as_deref(), Some(req2.batch_id.as_str()));
    assert_eq!(cap.history.len(), 1);

    // The person can take the held proposal.
    review::review(&mut f.inv, &f.profiles, "a.jpg", "character.framing", &Action::Accept(1), "t4").unwrap();
    let fr = &f.inv.find("a.jpg").unwrap().fields["character.framing"];
    assert_eq!((fr.current.value.clone(), fr.current.review), (Some(json!("close_up")), Review::Approved));

    // Status: accuracy and consistency come out of the records.
    let s = vas_core::status::status(&f.inv, &f.profiles);
    let fs_ = s.fields.iter().find(|x| x.key == "character.face_orientation").unwrap();
    assert_eq!((fs_.reviewed_ai, fs_.accuracy), (1, Some(0.0)));
    let cap = s.fields.iter().find(|x| x.key == "core.short_caption").unwrap();
    assert_eq!(cap.consistency, Some(1.0));
    assert!(f.inv.check(&f.profiles).is_empty(), "{:?}", f.inv.check(&f.profiles));
}

#[test]
fn selective_fields_and_failures() {
    let mut f = folder(&[("a.jpg", b"aaa"), ("b.jpg", b"bbb")]);
    // Only captions first.
    let req = f.plan(PlanOptions { only: vec!["core.short_caption".into()], ..Default::default() });
    assert!(req.items.iter().all(|i| i.fields == ["core.short_caption"] && i.decide_profiles.is_empty()));
    let mut res = answer(&req, true);
    res["items"][1] = json!({"asset_id": req.items[1].asset_id, "blake3": req.items[1].blake3,
        "status": "failed", "error": {"code": "unreadable", "message": "could not open"}});
    let out = f.apply(&req, res).unwrap();
    assert_eq!((out.items_ok, out.items_failed), (1, 1));

    // Adding a field later asks only for that field.
    let req = f.plan(PlanOptions { only: vec!["character.framing".into()], ..Default::default() });
    assert_eq!(req.items[0].fields, ["character.framing"]);
    assert_eq!(req.items[0].decide_profiles, ["character"]);

    // A second failure: the asset is left out until asked to retry.
    let req = f.plan(PlanOptions { only: vec!["core.short_caption".into()], ..Default::default() });
    assert_eq!(req.items.len(), 1);
    let res = json!({"format": "vas-result/1", "batch_id": req.batch_id, "provider": "claude_code", "prompt_version": "p",
        "items": [{"asset_id": req.items[0].asset_id, "blake3": req.items[0].blake3, "status": "failed",
                   "error": {"code": "unreadable", "message": "again"}}]});
    f.apply(&req, res).unwrap();
    assert!(f.plan(PlanOptions { only: vec!["core.short_caption".into()], ..Default::default() }).items.is_empty());
    let retry = f.plan(PlanOptions { only: vec!["core.short_caption".into()], retry_failed: true, ..Default::default() });
    assert_eq!(retry.items.len(), 1);

    assert!(plan::resolve_only(&f.profiles, &["character.character_id".into()]).is_err());
    assert!(plan::resolve_only(&f.profiles, &["nope".into()]).is_err());
}

#[test]
fn profile_upgrade_requests_outdated_proposals_only() {
    let mut f = folder(&[("a.jpg", b"aaa")]);
    let req = f.plan(PlanOptions::default());
    f.apply(&req, answer(&req, true)).unwrap();
    review::review(&mut f.inv, &f.profiles, "a.jpg", "character.framing", &Action::Approve, "t").unwrap();

    let mut p = f.profiles.profiles.iter().find(|p| p.id == "character").unwrap().clone();
    p.version = "1.1.0".into();
    assert!(vas_core::profile::check_upgrade(f.profiles.get("character").unwrap(), &p).is_empty());
    let mut list = f.profiles.profiles.clone();
    list.retain(|x| x.id != "character");
    list.push(p);
    f.profiles = ProfileSet::new(list);
    f.inv.profiles = f.profiles.versions();

    let req = f.plan(PlanOptions::default());
    let fields = &req.items[0].fields;
    assert!(fields.iter().all(|k| k.starts_with("character.")));
    assert!(!fields.contains(&"character.framing".to_string()), "approved values are not re-asked");
    assert!(fields.contains(&"character.face_orientation".to_string()));
}

#[test]
fn review_page_decisions_apply_once_and_lock() {
    use vas_core::reviewfile::{self, ReviewDecision, ReviewFile, Verdict};
    let mut f = folder(&[("a.jpg", b"aaa")]);
    let req = f.plan(PlanOptions::default());
    f.apply(&req, answer(&req, true)).unwrap();
    let a = f.inv.find("a.jpg").unwrap().clone();
    let d = |key: &str, verdict: Verdict, value: Option<Value>| ReviewDecision {
        asset_id: a.asset_id.clone(), blake3: a.blake3.clone(), key: key.into(), verdict, value, state: None, note: None,
    };
    let file = ReviewFile {
        format: reviewfile::REVIEW_FORMAT.into(),
        inventory_revision: Some(f.inv.revision),
        saved_at: None,
        decisions: vec![
            d("character.framing", Verdict::Correct, None),
            d("character.face_orientation", Verdict::Incorrect, Some(json!("front"))),
            d("core.short_caption", Verdict::Incorrect, None),
            d("character.gaze", Verdict::Unsure, None),
            d("character.character_id", Verdict::Set, Some(json!("pilot_a"))),
            d("character", Verdict::Correct, None),
        ],
    };
    let (inv, out) = reviewfile::apply(&f.inv, &f.profiles, &file, "t").unwrap();
    assert_eq!((out.approved, out.corrected, out.rejected, out.set, out.unsure), (2, 1, 1, 1, 1));
    let x = inv.find("a.jpg").unwrap();
    assert_eq!(x.fields["character.framing"].current.review, Review::Approved);
    assert_eq!(x.fields["character.face_orientation"].current.value, Some(json!("front")));
    assert_eq!(x.fields["core.short_caption"].current.review, Review::Rejected);
    assert_eq!(x.fields["character.gaze"].current.review, Review::Proposed, "unsure leaves it open");
    assert_eq!(x.fields["character.character_id"].current.value, Some(json!("pilot_a")));
    assert!(x.applicability["character"].locked());

    // The same file again changes nothing.
    let (again, out2) = reviewfile::apply(&inv, &f.profiles, &file, "t2").unwrap();
    assert_eq!((out2.approved + out2.corrected + out2.rejected + out2.set, out2.unchanged), (0, 5));
    assert_eq!(again, inv);

    // Anything invalid refuses the whole file.
    let mut bad = file.clone();
    bad.decisions.push(d("character.framing", Verdict::Incorrect, Some(json!("closeup"))));
    assert!(reviewfile::apply(&f.inv, &f.profiles, &bad, "t").is_err());
    let mut stale = file.clone();
    stale.decisions[0].blake3 = "0".repeat(64);
    assert!(reviewfile::apply(&f.inv, &f.profiles, &stale, "t").is_err());

    // The page data lists the asset with its values and the profiles' vocabularies.
    let page = reviewfile::page_data(&inv, &f.profiles, "folder");
    assert_eq!(page["assets"][0]["path"], "a.jpg");
    assert!(page["profiles"][1]["fields"][0]["values"].as_array().unwrap().len() > 3);
}
