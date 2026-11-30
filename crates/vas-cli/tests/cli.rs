//! The `vas` binary end to end on synthetic files: originals untouched, only `.vas/` written.

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn vas(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_vas")).args(args).output().expect("run vas")
}

fn ok(args: &[&str]) -> String {
    let o = vas(args);
    assert!(o.status.success(), "vas {args:?} failed:\n{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap()
}

fn code(args: &[&str]) -> i32 {
    vas(args).status.code().unwrap_or(-1)
}

fn json_out(args: &[&str]) -> Value {
    serde_json::from_str(&ok(args)).expect("json output")
}

/// Every file outside `.vas`: (path → (blake3, size, mtime)).
fn snapshot(root: &Path) -> BTreeMap<PathBuf, (String, u64, std::time::SystemTime)> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.file_name().unwrap() == ".vas" {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else {
                let md = fs::metadata(&p).unwrap();
                let h = blake3::hash(&fs::read(&p).unwrap()).to_hex().to_string();
                out.insert(p, (h, md.len(), md.modified().unwrap()));
            }
        }
    }
    out
}

fn answer(req: &Value) -> Value {
    let items: Vec<Value> = req["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| {
            let mut values = serde_json::Map::new();
            for k in i["fields"].as_array().unwrap() {
                let k = k.as_str().unwrap();
                if k.starts_with("character.") {
                    continue; // answered not_applicable below
                }
                let v = match k {
                    "core.short_caption" => json!({"value": "테스트용 합성 이미지"}),
                    "core.detailed_caption" => json!({"value": "A synthetic test image with flat color."}),
                    "core.generation_caption" => json!({"value": "flat color test card"}),
                    "core.image_layout" => json!({"value": "single_image"}),
                    "core.subject_types" => json!({"value": ["other"]}),
                    _ => json!({"state": "unknown"}),
                };
                values.insert(k.into(), v);
            }
            let profiles: serde_json::Map<String, Value> = i["decide_profiles"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| (p.as_str().unwrap().to_string(), json!("not_applicable")))
                .collect();
            json!({"asset_id": i["asset_id"], "blake3": i["blake3"], "status": "ok", "profiles": profiles,
                   "values": values, "flags": [{"code": "low_quality", "note": "synthetic"}]})
        })
        .collect();
    json!({"format": "vas-result/1", "batch_id": req["batch_id"], "provider": "claude_code",
           "model": "test-model", "prompt_version": "classify-images/1.0.0", "items": items})
}

#[test]
fn hashes_match_media_organizer_and_the_blake3_test_vector() {
    let d = tempfile::tempdir().unwrap();
    let empty = d.path().join("empty.jpg");
    fs::write(&empty, b"").unwrap();
    let big = d.path().join("big.png");
    fs::write(&big, (0..3_000_000u32).map(|i| (i % 251) as u8).collect::<Vec<_>>()).unwrap();
    let out = ok(&["hash", empty.to_str().unwrap(), big.to_str().unwrap()]);
    let lines: Vec<&str> = out.lines().collect();
    // Published BLAKE3 hash of the empty input.
    assert!(lines[0].starts_with("af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"));
    assert!(lines[1].starts_with(&media_core::journal::hash_file(&big).unwrap()));
    assert!(lines[1].starts_with(&blake3::hash(&fs::read(&big).unwrap()).to_hex().to_string()));
}

#[test]
fn full_workflow_leaves_originals_untouched() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    fs::write(root.join("수지의 사진 ’01.jpg"), b"jpeg-ish bytes 1").unwrap();
    fs::write(root.join("b.png"), b"png-ish bytes 2").unwrap();
    fs::create_dir(root.join("sub")).unwrap();
    fs::write(root.join("sub").join("c.jpg"), b"jpeg-ish bytes 3").unwrap();
    fs::write(root.join("phone.heic"), b"heic bytes").unwrap();
    let before = snapshot(root);
    let f = root.to_str().unwrap();

    // Preview before anything exists: writes nothing.
    let dry = json_out(&["scan", f, "--dry-run", "--recursive", "--json"]);
    assert_eq!(dry["files"], 4);
    assert!(!root.join(".vas").exists());

    assert_eq!(code(&["init", f]), 2, "profiles must be chosen explicitly");
    ok(&["init", f, "--profile", "character", "--recursive"]);
    let scan = json_out(&["scan", f, "--json"]);
    assert_eq!(scan["new"].as_array().unwrap().len(), 4);
    assert_eq!(scan["not_viewable"], json!(["phone.heic"]));

    let dry = json_out(&["plan", f, "--dry-run", "--json"]);
    assert_eq!(dry["summary"]["assets_needing_work"], 3);
    assert!(fs::read_dir(root.join(".vas/work")).unwrap().next().is_none(), "dry run writes no request");

    // An interrupted batch is simply planned again.
    let abandoned = json_out(&["plan", f, "--limit", "2", "--json"]);
    let plan1 = json_out(&["plan", f, "--limit", "2", "--json"]);
    assert_ne!(abandoned["request"]["batch_id"], plan1["request"]["batch_id"]);
    let ids = |v: &Value| -> Vec<Value> { v["request"]["items"].as_array().unwrap().iter().map(|i| i["asset_id"].clone()).collect() };
    assert_eq!(ids(&abandoned), ids(&plan1), "the same work is offered again");
    assert!(!Path::new(abandoned["request_file"].as_str().unwrap()).exists(), "the abandoned request was cleared");
    let stale = root.join(".vas/work/stale.result.json");
    fs::write(&stale, serde_json::to_vec(&answer(&abandoned["request"])).unwrap()).unwrap();
    assert_eq!(code(&["apply", f, stale.to_str().unwrap()]), 1, "a replaced request cannot be applied");

    // Apply batch 1, then batch 2.
    let r1 = root.join(".vas/work/r1.json");
    fs::write(&r1, serde_json::to_vec(&answer(&plan1["request"])).unwrap()).unwrap();
    let applied = json_out(&["apply", f, r1.to_str().unwrap(), "--json"]);
    assert_eq!(applied["outcome"]["items_ok"], 2);
    // Same file again: harmless.
    assert_eq!(json_out(&["apply", f, r1.to_str().unwrap(), "--json"])["already_applied"], true);
    // Same batch id, different content: refused.
    let mut other = answer(&plan1["request"]);
    other["items"][0]["values"]["core.short_caption"] = json!({"value": "다른 설명"});
    let r1b = root.join(".vas/work/r1b.json");
    fs::write(&r1b, serde_json::to_vec(&other).unwrap()).unwrap();
    assert_eq!(code(&["apply", f, r1b.to_str().unwrap()]), 1);

    let plan2 = json_out(&["plan", f, "--json"]);
    assert_eq!(plan2["request"]["items"].as_array().unwrap().len(), 1);
    let r2 = root.join(".vas/work/r2.json");
    fs::write(&r2, serde_json::to_vec(&answer(&plan2["request"])).unwrap()).unwrap();
    ok(&["apply", f, r2.to_str().unwrap()]);
    assert_eq!(json_out(&["plan", f, "--json"])["done"], true);

    // A person's decision, then an evaluation run that must not overwrite it.
    ok(&["review", f, "b.png", "core.short_caption", "set=사람이 고친 설명"]);
    ok(&["review", f, "sub/c.jpg", "core.image_layout", "approve"]);
    let ev = json_out(&["plan", f, "--force", "--json"]);
    assert_eq!(ev["request"]["evaluation"], true);
    let mut ev_ans = answer(&ev["request"]);
    for it in ev_ans["items"].as_array_mut().unwrap() {
        it["values"]["core.image_layout"] = json!({"value": "collage"});
    }
    let r3 = root.join(".vas/work/r3.json");
    fs::write(&r3, serde_json::to_vec(&ev_ans).unwrap()).unwrap();
    let out = json_out(&["apply", f, r3.to_str().unwrap(), "--json"]);
    assert!(out["outcome"]["held"].as_u64().unwrap() >= 2);

    let inv: Value = serde_json::from_str(&fs::read_to_string(root.join(".vas/inventory.json")).unwrap()).unwrap();
    let find = |p: &str| inv["assets"].as_array().unwrap().iter().find(|a| a["locations"][0]["path"] == p).unwrap().clone();
    let b = find("b.png");
    assert_eq!(b["fields"]["core.short_caption"]["current"]["value"], "사람이 고친 설명");
    assert_eq!(b["fields"]["core.short_caption"]["proposals"][0]["value"], "테스트용 합성 이미지");
    let c = find("sub/c.jpg");
    assert_eq!(c["fields"]["core.image_layout"]["current"]["value"], "single_image");
    assert_eq!(c["fields"]["core.image_layout"]["current"]["review"], "approved");
    assert!(inv["runs"].as_object().unwrap().values().all(|r| r["model"] == "test-model" && r["prompt_version"] == "classify-images/1.0.0"));

    let st = json_out(&["status", f, "--json"]);
    assert_eq!(st["assets_present"], 4);
    ok(&["status", f]);
    ok(&["validate", f]);

    // The log recorded the rejections as well as the applies.
    let log: Value = serde_json::from_str(&fs::read_to_string(root.join(".vas/analysis_log.json")).unwrap()).unwrap();
    let kinds: Vec<&str> = log["entries"].as_array().unwrap().iter().map(|e| e["kind"].as_str().unwrap()).collect();
    assert!(kinds.contains(&"rejected") && kinds.contains(&"applied") && kinds.contains(&"review"));

    // Originals: same names, bytes, sizes and times; nothing new outside .vas.
    assert_eq!(snapshot(root), before);
    let top: Vec<String> = fs::read_dir(root).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(top.iter().filter(|n| n.starts_with('.')).collect::<Vec<_>>(), [".vas"]);
}

#[test]
fn tampered_requests_cannot_reach_outside_the_folder() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("photos");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("a.jpg"), b"a").unwrap();
    fs::write(d.path().join("outside.jpg"), b"a").unwrap();
    let f = root.to_str().unwrap();
    ok(&["init", f, "--profile", "core"]);
    ok(&["scan", f]);
    let plan = json_out(&["plan", f, "--json"]);
    let req_file = plan["request_file"].as_str().unwrap().to_string();
    let mut req: Value = serde_json::from_str(&fs::read_to_string(&req_file).unwrap()).unwrap();
    req["items"][0]["path"] = json!("../outside.jpg");
    fs::write(&req_file, serde_json::to_vec(&req).unwrap()).unwrap();
    let res = root.join(".vas/work/r.json");
    fs::write(&res, serde_json::to_vec(&answer(&plan["request"])).unwrap()).unwrap();
    let o = vas(&["apply", f, res.to_str().unwrap(), "--json"]);
    assert_eq!(o.status.code(), Some(1));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(v["issues"][0]["message"].as_str().unwrap().contains("leaves the folder"));

    // A batch id that could name a path is refused before any file is opened.
    let mut evil = answer(&plan["request"]);
    evil["batch_id"] = json!("../../x");
    fs::write(&res, serde_json::to_vec(&evil).unwrap()).unwrap();
    let o = vas(&["apply", f, res.to_str().unwrap(), "--json"]);
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["issues"][0]["code"], "invalid_batch_id");
}

#[test]
fn a_held_lock_blocks_writers_until_released() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().to_str().unwrap();
    fs::write(d.path().join("a.jpg"), b"a").unwrap();
    ok(&["init", f, "--profile", "core"]);
    fs::write(d.path().join(".vas/lock"), b"{\"pid\":1}").unwrap();
    assert_eq!(code(&["scan", f]), 3);
    ok(&["unlock", f]);
    ok(&["scan", f]);
}

#[test]
fn profiles_can_be_added_and_upgraded_but_not_weakened() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().to_str().unwrap();
    ok(&["init", f, "--profile", "character"]);
    assert!(ok(&["init", f, "--profile", "landscape"]).contains("added landscape"));

    let shown = ok(&["profiles", "show", "landscape"]);
    let mut p: Value = serde_json::from_str(&shown).unwrap();
    let file = d.path().join("landscape-next.json");
    p["version"] = json!("1.1.0");
    p["fields"].as_array_mut().unwrap().pop();
    fs::write(&file, serde_json::to_vec(&p).unwrap()).unwrap();
    assert_eq!(code(&["init", f, "--profile", file.to_str().unwrap()]), 1, "removing a field is refused");

    let mut p: Value = serde_json::from_str(&shown).unwrap();
    p["version"] = json!("1.1.0");
    p["fields"][0]["values"][0]["deprecated"] = json!(true);
    fs::write(&file, serde_json::to_vec(&p).unwrap()).unwrap();
    assert!(ok(&["init", f, "--profile", file.to_str().unwrap()]).contains("landscape 1.0.0 → 1.1.0"));
    ok(&["validate", f]);
}

#[test]
fn review_server_serves_only_its_own_page_and_images() {
    use std::io::{Read, Write};
    let d = tempfile::tempdir().unwrap();
    let f = d.path().to_str().unwrap();
    fs::write(d.path().join("a.jpg"), b"jpeg bytes").unwrap();
    fs::write(d.path().join("secret.txt"), b"not an image").unwrap();
    ok(&["init", f, "--profile", "core"]);
    ok(&["scan", f]);
    ok(&["review-page", f]);
    let page = fs::read_to_string(d.path().join(".vas/review/index.html")).unwrap();
    assert!(page.contains("\"server\":false") && page.contains("a.jpg"));

    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string();
    let mut child = Command::new(env!("CARGO_BIN_EXE_vas")).args(["review-serve", f, "--port", &port])
        .stdout(std::process::Stdio::piped()).spawn().unwrap();
    let mut first = [0u8; 200];
    let n = child.stdout.as_mut().unwrap().read(&mut first).unwrap();
    let line = String::from_utf8_lossy(&first[..n]).to_string();
    let token = line.split("t=").nth(1).unwrap().split_whitespace().next().unwrap().to_string();
    let get = |path: &str, host: &str| -> String {
        let mut s = std::net::TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
        write!(s, "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).ok();
        out
    };
    let host = format!("127.0.0.1:{port}");
    assert!(get(&format!("/?t={token}"), &host).starts_with("HTTP/1.1 200"));
    assert!(get("/", &host).starts_with("HTTP/1.1 403"), "no token");
    assert!(get(&format!("/?t={token}"), "evil.example").starts_with("HTTP/1.1 403"), "other host");
    assert!(get(&format!("/img/..%2Fsecret.txt?t={token}"), &host).starts_with("HTTP/1.1 404"));
    let inv: Value = serde_json::from_str(&fs::read_to_string(d.path().join(".vas/inventory.json")).unwrap()).unwrap();
    let id = inv["assets"][0]["asset_id"].as_str().unwrap().to_string();
    let img = get(&format!("/img/{id}?t={token}"), &host);
    assert!(img.starts_with("HTTP/1.1 200") && img.ends_with("jpeg bytes"));

    let body = r#"{"format":"vas-review/1","decisions":[]}"#;
    let mut s = std::net::TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
    write!(s, "POST /save?t={token} HTTP/1.1\r\nHost: {host}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
    let mut resp = String::new();
    s.read_to_string(&mut resp).ok();
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    child.kill().ok();
    child.wait().ok();
    assert!(d.path().join(".vas/review/review.json").is_file());
    ok(&["review-import", f]);
}
