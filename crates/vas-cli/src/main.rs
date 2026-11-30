//! `vas` — keeps the portable image inventory of a folder (`<folder>/.vas/`).
//!
//! The deterministic half of image classification: hashing (Media Organizer's own BLAKE3
//! function), registering files, planning batches, validating and merging results, and
//! recording reviews. The visual analysis itself is done by whoever writes the result file
//! (the `classify-images` Claude Code Skill). This program makes no network connections,
//! calls no AI service, and never writes to an image: it writes only inside `.vas/`.

use media_core::journal::hash_file;
use serde_json::json;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use vas_core::apply::{self, Seen};
use vas_core::inventory::{Inventory, Presence};
use vas_core::plan::{self, PlanOptions, Request};
use vas_core::profile::{self, AssignedBy, Profile, ProfileSet, CORE};
use vas_core::review::{self, Action};
use vas_core::store::{write_atomic, Store};
use vas_core::{now, reviewfile, scan, status, Error, Issue, Result};

// Output that ends quietly when the reader goes away (`vas status | head`), instead of panicking.
macro_rules! println {
    ($($t:tt)*) => {{
        use std::io::Write as _;
        if writeln!(std::io::stdout(), $($t)*).is_err() {
            std::process::exit(0);
        }
    }};
}
macro_rules! print {
    ($($t:tt)*) => {{
        use std::io::Write as _;
        if write!(std::io::stdout(), $($t)*).is_err() {
            std::process::exit(0);
        }
    }};
}

const HELP: &str = "\
vas — portable image inventory for a folder (.vas/). No network, no AI, never writes to images.

USAGE
  vas profiles                                  list the built-in profiles
  vas profiles show <id|file.json>              print a profile
  vas init <folder> --profile <id|file>...      start (or extend) an inventory; core is always included
         [--recursive | --no-recursive]
  vas scan <folder> [--recursive | --no-recursive] [--dry-run] [--json]
                                                register images by full BLAKE3; report new, changed,
                                                moved, copied, missing. --dry-run hashes and writes nothing
  vas plan <folder> [--fields a,b] [--limit N] [--force] [--retry-failed] [--dry-run] [--json]
                                                the next batch to analyze; --dry-run shows the scope only;
                                                --force = evaluation mode (never overwrites reviewed values)
  vas guide <folder> [--fields a,b]             field definitions and vocabularies, for the classifier
  vas apply <folder> <result.json> [--json]     validate and merge a result batch (all or nothing)
  vas review <folder> <asset|path> <key> <action>
                                                approve | reject | set=<v> | unknown | not_applicable |
                                                accept=<n> | applies | not_applies   (locks the value)
  vas status <folder> [--json]                  coverage, review state, accuracy, consistency
  vas validate <folder>                         check the whole inventory
  vas hash <file>...                            BLAKE3 of files, as Media Organizer computes it
  vas unlock <folder>                           remove a stale lock left by a crashed process
  vas review-serve <folder> [--port N] [--open] the review page on this PC only (127.0.0.1), autosaving
                                                decisions to .vas/review/review.json
  vas review-page <folder>                      the review page as a standalone file (.vas/review/index.html)
  vas review-import <folder> [review.json]      record the decisions from the review page (locks them)

EXIT CODES  0 ok · 1 rejected (nothing changed) · 2 usage · 3 locked · 4 changed underneath · 5 I/O
";

struct Args {
    pos: Vec<String>,
    flags: Vec<(String, Option<String>)>,
}

impl Args {
    fn parse(raw: Vec<String>) -> Args {
        const WITH_VALUE: &[&str] = &["--profile", "--fields", "--limit", "--port"];
        let mut pos = Vec::new();
        let mut flags = Vec::new();
        let mut it = raw.into_iter();
        while let Some(a) = it.next() {
            if let Some((k, v)) = a.split_once('=').filter(|_| a.starts_with("--")) {
                flags.push((k.to_string(), Some(v.to_string())));
            } else if WITH_VALUE.contains(&a.as_str()) {
                flags.push((a, it.next()));
            } else if a.starts_with("--") {
                flags.push((a, None));
            } else {
                pos.push(a);
            }
        }
        Args { pos, flags }
    }
    fn has(&self, k: &str) -> bool {
        self.flags.iter().any(|(f, _)| f == k)
    }
    fn values(&self, k: &str) -> Vec<String> {
        self.flags.iter().filter(|(f, _)| f == k).filter_map(|(_, v)| v.clone()).collect()
    }
    fn list(&self, k: &str) -> Vec<String> {
        self.values(k).iter().flat_map(|v| v.split(',')).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
    }
    fn folder(&self, i: usize) -> Result<PathBuf> {
        self.pos.get(i).map(PathBuf::from).ok_or_else(|| Error::Usage("missing <folder>".into()))
    }
}

fn hash(p: &Path) -> std::result::Result<String, String> {
    hash_file(p).map_err(|e| format!("{e:#}"))
}

fn exts() -> Vec<&'static str> {
    media_core::media::PHOTO_EXT.to_vec()
}

fn print_json(v: &impl vas_core::Serialize) {
    println!("{}", serde_json::to_string_pretty(v).expect("serializable"));
}

fn load_profile_arg(arg: &str) -> Result<Profile> {
    if let Some(p) = profile::builtin().into_iter().find(|p| p.id == arg) {
        return Ok(p);
    }
    let path = Path::new(arg);
    if path.is_file() {
        let text = fs::read_to_string(path).map_err(|e| Error::Io(format!("cannot read {arg}: {e}")))?;
        return Profile::parse(&text);
    }
    Err(Error::Usage(format!("`{arg}` is neither a built-in profile (see `vas profiles`) nor a profile file")))
}

/// A relative inventory path as a file under the folder, refusing anything that could leave it.
fn safe_join(root: &Path, rel: &str) -> std::result::Result<PathBuf, String> {
    let p = Path::new(rel);
    if rel.is_empty() || p.is_absolute() || rel.contains('\\') || (cfg!(windows) && rel.contains(':')) {
        return Err(format!("`{rel}` is not a relative path inside the folder"));
    }
    let mut out = root.to_path_buf();
    for c in p.components() {
        match c {
            Component::Normal(s) if s != ".vas" => out.push(s),
            _ => return Err(format!("`{rel}` leaves the folder or enters .vas")),
        }
    }
    Ok(out)
}

fn cmd_profiles(a: &Args) -> Result<()> {
    if a.pos.get(1).map(String::as_str) == Some("show") {
        let id = a.pos.get(2).ok_or_else(|| Error::Usage("vas profiles show <id|file>".into()))?;
        print_json(&load_profile_arg(id)?);
        return Ok(());
    }
    for p in profile::builtin() {
        let ai = p.fields.iter().filter(|f| f.assigned_by == AssignedBy::Ai).count();
        println!("{:<11} {:<7} {} / {}  — {} fields ({} analyzed, {} by hand)", p.id, p.version, p.label.en, p.label.ko, p.fields.len(), ai, p.fields.len() - ai);
        println!("            applies when: {}", p.applies_when);
    }
    Ok(())
}

fn cmd_init(a: &Args) -> Result<()> {
    let store = Store::open(&a.folder(1)?)?;
    let wanted = a.values("--profile");
    let _lock = store.lock()?;
    let t = now();
    if !store.initialized() {
        if wanted.is_empty() {
            return Err(Error::Usage("choose the profile(s): --profile core, --profile character … (see `vas profiles`)".into()));
        }
        let mut list: Vec<Profile> = Vec::new();
        for w in std::iter::once(CORE.to_string()).chain(wanted) {
            let p = load_profile_arg(&w)?;
            if !list.iter().any(|x| x.id == p.id) {
                list.push(p);
            }
        }
        let set = ProfileSet::new(list);
        let issues = set.validate();
        if !issues.is_empty() {
            return Err(Error::Invalid(issues));
        }
        let mut inv = Inventory::new(&t);
        inv.profiles = set.versions();
        inv.settings.recursive = a.has("--recursive");
        store.ensure_dirs()?;
        store.save_profiles(&set)?;
        store.save_inventory(&mut inv, 0, &t)?;
        store.append_log(json!({"kind": "init", "profiles": set.versions(), "recursive": inv.settings.recursive}))?;
        println!("Created {} with profiles: {}", store.dir.display(), fmt_versions(&set));
        println!("Next: vas scan \"{}\"", store.root.display());
        return Ok(());
    }

    let mut set = store.load_profiles()?;
    let mut inv = store.load_inventory()?;
    let read = inv.revision;
    let mut changes = Vec::new();
    for w in wanted {
        let p = load_profile_arg(&w)?;
        match set.profiles.iter().position(|x| x.id == p.id) {
            Some(i) if set.profiles[i].version == p.version => {
                if set.profiles[i] != p {
                    return Err(Error::Invalid(vec![Issue::new(
                        "incompatible_profile",
                        format!("`{}` {} differs from the pinned copy; raise its version", p.id, p.version),
                    )]));
                }
            }
            Some(i) => {
                let issues = profile::check_upgrade(&set.profiles[i], &p);
                if !issues.is_empty() {
                    return Err(Error::Invalid(issues));
                }
                changes.push(format!("{} {} → {}", p.id, set.profiles[i].version, p.version));
                set.profiles[i] = p;
            }
            None => {
                changes.push(format!("added {} {}", p.id, p.version));
                set.profiles.push(p);
            }
        }
    }
    let set = ProfileSet::new(set.profiles);
    let rec = if a.has("--recursive") {
        Some(true)
    } else if a.has("--no-recursive") {
        Some(false)
    } else {
        None
    };
    if let Some(r) = rec.filter(|r| *r != inv.settings.recursive) {
        inv.settings.recursive = r;
        changes.push(format!("recursive = {r}"));
    }
    if changes.is_empty() {
        println!("Nothing to change. Profiles: {}", fmt_versions(&set));
        return Ok(());
    }
    store.ensure_dirs()?;
    store.save_profiles(&set)?;
    inv.profiles = set.versions();
    store.save_inventory(&mut inv, read, &t)?;
    store.append_log(json!({"kind": "init", "changes": changes}))?;
    println!("Updated: {}", changes.join("; "));
    Ok(())
}

fn fmt_versions(set: &ProfileSet) -> String {
    set.profiles.iter().map(|p| format!("{} {}", p.id, p.version)).collect::<Vec<_>>().join(", ")
}

fn cmd_scan(a: &Args) -> Result<()> {
    let store = Store::open(&a.folder(1)?)?;
    let exts = exts();
    if a.has("--dry-run") {
        let inv = if store.initialized() { Some(store.load_inventory()?) } else { None };
        let recursive = a.has("--recursive") || (!a.has("--no-recursive") && inv.as_ref().is_some_and(|i| i.settings.recursive));
        let rep = scan::preview(&store.root, inv.as_ref(), recursive, &exts);
        if a.has("--json") {
            print_json(&rep);
        } else {
            println!("Dry run (nothing hashed or written), recursive = {recursive}");
            println!("  images found: {}   new: {}   changed: {}   unchanged: {}   missing: {}", rep.files, rep.new.len(), rep.changed.len(), rep.unchanged, rep.missing.len());
            println!("  not viewable by Claude Code: {}", rep.not_viewable.len());
            print_errors(&rep.errors);
        }
        return Ok(());
    }
    let _lock = store.lock()?;
    let mut inv = store.load_inventory()?;
    let read = inv.revision;
    if a.has("--recursive") {
        inv.settings.recursive = true;
    } else if a.has("--no-recursive") {
        inv.settings.recursive = false;
    }
    let t = now();
    let rep = scan::scan(&store.root, &mut inv, &exts, &hash, &t);
    store.save_inventory(&mut inv, read, &t)?;
    store.append_log(json!({
        "kind": "scan", "files": rep.files, "new": rep.new.len(), "changed": rep.changed.len(),
        "moved": rep.moved.len(), "copies": rep.copies.len(), "rediscovered": rep.rediscovered.len(),
        "missing": rep.missing.len(), "errors": rep.errors.len(), "recursive": inv.settings.recursive,
    }))?;
    if a.has("--json") {
        print_json(&rep);
    } else {
        println!("Scanned {} image(s) (recursive = {}); hashed {}.", rep.files, inv.settings.recursive, rep.hashed);
        println!("  new {} · changed {} · moved {} · extra copies {} · back again {} · missing {} · unchanged {}",
            rep.new.len(), rep.changed.len(), rep.moved.len(), rep.copies.len(), rep.rediscovered.len(), rep.missing.len(), rep.unchanged);
        println!("  assets: {} present, {} absent; not viewable by Claude Code: {}", rep.assets_present, rep.assets_absent, rep.not_viewable.len());
        for s in &rep.skipped_inventories {
            println!("  skipped {s}/ (it has its own .vas inventory)");
        }
        print_errors(&rep.errors);
    }
    Ok(())
}

fn print_errors(errors: &[(String, String)]) {
    for (p, e) in errors {
        println!("  ! {p}: {e}");
    }
}

fn cmd_plan(a: &Args) -> Result<()> {
    let store = Store::open(&a.folder(1)?)?;
    let _lock = store.lock()?;
    let inv = store.load_inventory()?;
    let profiles = store.load_profiles()?;
    let limit = match a.values("--limit").first() {
        Some(v) => v.parse().map_err(|_| Error::Usage(format!("--limit {v} is not a number")))?,
        None => 0,
    };
    let opts = PlanOptions { only: a.list("--fields"), limit, force: a.has("--force"), retry_failed: a.has("--retry-failed") };
    let (req, sum) = plan::plan(&store.root, &inv, &profiles, &opts, &now())?;
    if a.has("--dry-run") {
        if a.has("--json") {
            print_json(&json!({"dry_run": true, "evaluation": opts.force, "summary": sum}));
        } else {
            println!("Dry run{} — nothing written.", if opts.force { " (evaluation mode)" } else { "" });
            println!("  assets to analyze: {}   field values to produce: {}   batches of {}: ~{}",
                sum.assets_needing_work, sum.field_requests, if limit == 0 { plan::DEFAULT_LIMIT } else { limit }, sum.batches_estimate);
            for (p, n) in &sum.undecided_profiles {
                println!("  `{p}` applicability to decide on {n} asset(s)");
            }
            for (k, n) in &sum.per_field {
                println!("    {k:<34} {n}");
            }
            println!("  left out: {} not viewable, {} absent, {} failing repeatedly", sum.not_viewable, sum.absent, sum.skipped_failed);
        }
        return Ok(());
    }
    // Requests hold no data; an unfinished one is simply replaced.
    if let Ok(rd) = fs::read_dir(store.work_dir()) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().ends_with(".request.json") {
                let _ = fs::remove_file(e.path());
            }
        }
    }
    if req.items.is_empty() {
        if a.has("--json") {
            print_json(&json!({"done": true, "summary": sum}));
        } else {
            println!("Nothing to analyze. ({} not viewable, {} failing repeatedly)", sum.not_viewable, sum.skipped_failed);
        }
        return Ok(());
    }
    store.ensure_dirs()?;
    let req_path = store.work_dir().join(format!("{}.request.json", req.batch_id));
    let result_path = store.work_dir().join(format!("{}.result.json", req.batch_id));
    write_atomic(&req_path, &serde_json::to_vec_pretty(&req).expect("serializable"))?;
    if a.has("--json") {
        print_json(&json!({
            "done": false, "request_file": req_path.display().to_string(),
            "result_file": result_path.display().to_string(), "remaining_assets": sum.assets_needing_work,
            "request": req,
        }));
    } else {
        println!("Batch {} — {} asset(s); {} asset(s) need work in all.", req.batch_id, req.items.len(), sum.assets_needing_work);
        println!("  request: {}", req_path.display());
        println!("  write the result to: {}", result_path.display());
    }
    Ok(())
}

fn cmd_guide(a: &Args) -> Result<()> {
    let store = Store::open(&a.folder(1)?)?;
    let profiles = store.load_profiles()?;
    let only = plan::resolve_only(&profiles, &a.list("--fields"))?;
    for p in &profiles.profiles {
        let fields: Vec<_> = p.fields.iter().filter(|f| f.assigned_by == AssignedBy::Ai && (only.is_empty() || only.contains(&p.key(&f.id)))).collect();
        if fields.is_empty() {
            continue;
        }
        println!("## Profile `{}` {} — {} / {}", p.id, p.version, p.label.en, p.label.ko);
        println!("Applies when: {}\n", p.applies_when);
        for f in fields {
            let kind = match (f.kind, f.cardinality) {
                (profile::FieldType::Text, _) => format!("text, {}, at most {} characters", f.lang.as_deref().unwrap_or("any language"), f.max_len.unwrap_or(0)),
                (_, profile::Cardinality::Single) => "one value".to_string(),
                (_, profile::Cardinality::Multi) => format!("list of 1–{} values", f.max_items.map_or("n".into(), |n| n.to_string())),
            };
            println!("### `{}` — {} ({kind}; {})", p.key(&f.id), f.label.en, if f.tier == profile::Tier::Core { "core" } else { "extended" });
            if !f.guidance.is_empty() {
                println!("{}", f.guidance);
            }
            for v in f.values.iter().filter(|v| !v.deprecated) {
                if v.guidance.is_empty() {
                    println!("- `{}` — {}", v.id, v.label.en);
                } else {
                    println!("- `{}` — {}: {}", v.id, v.label.en, v.guidance);
                }
            }
            println!();
        }
    }
    let human: Vec<String> = profiles.profiles.iter().flat_map(|p| p.fields.iter().filter(|f| f.assigned_by == AssignedBy::Human).map(|f| p.key(&f.id))).collect();
    if !human.is_empty() {
        println!("Filled by a person, never by analysis: {}", human.join(", "));
    }
    Ok(())
}

fn cmd_apply(a: &Args) -> Result<()> {
    let store = Store::open(&a.folder(1)?)?;
    let result_path = a.pos.get(2).ok_or_else(|| Error::Usage("vas apply <folder> <result.json>".into()))?;
    let raw = fs::read(result_path).map_err(|e| Error::Io(format!("cannot read {result_path}: {e}")))?;
    let _lock = store.lock()?;
    let mut inv = store.load_inventory()?;
    let profiles = store.load_profiles()?;
    let read = inv.revision;

    let reject = |issues: Vec<Issue>, batch: Option<&str>| -> Result<()> {
        store.append_log(json!({"kind": "rejected", "batch_id": batch, "file": result_path, "issues": issues}))?;
        Err(Error::Invalid(issues))
    };
    let (batch, digest) = match apply::parse(&raw) {
        Ok(x) => x,
        Err(issues) => return reject(issues, None),
    };
    let id_ok = !batch.batch_id.is_empty() && batch.batch_id.len() <= 64 && batch.batch_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if !id_ok {
        return reject(vec![Issue::new("invalid_batch_id", "batch_id may hold only letters, digits and '-'")], None);
    }
    match apply::seen(&inv, &batch, &digest) {
        Seen::SameContent => {
            if a.has("--json") {
                print_json(&json!({"applied": false, "already_applied": true, "batch_id": batch.batch_id}));
            } else {
                println!("Batch {} was already applied with this exact content; nothing to do.", batch.batch_id);
            }
            return Ok(());
        }
        Seen::DifferentContent => {
            return reject(vec![Issue::new("conflicting_duplicate", format!("batch {} was already applied with different content; plan a new batch instead", batch.batch_id))], Some(&batch.batch_id));
        }
        Seen::New => {}
    }
    let req_path = store.work_dir().join(format!("{}.request.json", batch.batch_id));
    let req: Request = match fs::read(&req_path).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
        Some(r) => r,
        None => return reject(vec![Issue::new("unknown_batch", format!("no open request {} (plan a batch with `vas plan` first)", batch.batch_id))], Some(&batch.batch_id)),
    };
    let root = store.root.clone();
    let verify = |rel: &str| -> std::result::Result<String, String> { hash(&safe_join(&root, rel)?) };
    let issues = apply::validate(&inv, &profiles, &req, &batch, &verify);
    if !issues.is_empty() {
        return reject(issues, Some(&batch.batch_id));
    }
    let t = now();
    let out = apply::merge(&mut inv, &profiles, &req, &batch, &digest, &t);
    store.save_inventory(&mut inv, read, &t)?;
    let _ = fs::remove_file(&req_path);
    store.append_log(json!({
        "kind": "applied", "batch_id": batch.batch_id, "provider": batch.provider, "model": batch.model,
        "prompt_version": batch.prompt_version, "profiles": profiles.versions(), "evaluation": req.evaluation,
        "outcome": out,
    }))?;
    if a.has("--json") {
        print_json(&json!({"applied": true, "outcome": out}));
    } else {
        println!("Applied batch {}: {} ok, {} failed.", out.batch_id, out.items_ok, out.items_failed);
        println!("  new values {} · replaced {} · same again {} · confirmed reviewed {} · held beside reviewed {} · not returned {}",
            out.set, out.replaced, out.unchanged, out.confirmed, out.held, out.not_processed);
        for f in &out.failures {
            println!("  ! [{}] {}", f.code, f.message);
        }
    }
    Ok(())
}

fn cmd_review(a: &Args) -> Result<()> {
    let store = Store::open(&a.folder(1)?)?;
    let (Some(target), Some(key), Some(action)) = (a.pos.get(2), a.pos.get(3), a.pos.get(4)) else {
        return Err(Error::Usage("vas review <folder> <asset|path> <profile.field | profile> <action>".into()));
    };
    let action = Action::parse(action)?;
    let _lock = store.lock()?;
    let mut inv = store.load_inventory()?;
    let profiles = store.load_profiles()?;
    let read = inv.revision;
    let t = now();
    let what = review::review(&mut inv, &profiles, target, key, &action, &t)?;
    let asset_id = inv.find(target).map(|x| x.asset_id.clone());
    store.save_inventory(&mut inv, read, &t)?;
    store.append_log(json!({"kind": "review", "asset_id": asset_id, "key": key, "action": format!("{action:?}")}))?;
    println!("{what}");
    Ok(())
}

fn pct(x: Option<f64>) -> String {
    x.map_or("—".into(), |v| format!("{:.0}%", v * 100.0))
}

fn cmd_status(a: &Args) -> Result<()> {
    let store = Store::open(&a.folder(1)?)?;
    let inv = store.load_inventory()?;
    let profiles = store.load_profiles()?;
    let s = status::status(&inv, &profiles);
    if a.has("--json") {
        print_json(&s);
        return Ok(());
    }
    println!("{} — revision {}, profiles: {}", store.root.display(), s.revision, fmt_versions(&profiles));
    println!("Assets: {} present, {} absent · not viewable {} · failing {} · runs {}", s.assets_present, s.assets_absent, s.not_viewable, s.failing, s.runs);
    for (p, (y, n, u)) in &s.applicability {
        println!("Profile `{p}`: applies {y} · does not apply {n} · undecided {u}");
    }
    if !s.flags.is_empty() {
        println!("Flags: {}", s.flags.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(" · "));
    }
    println!("\n{:<34} {:>9} {:>5} {:>4} {:>4} {:>5} {:>5} {:>5} {:>4} {:>5} {:>9} {:>12}",
        "field", "values", "known", "unk", "n/a", "AI", "appr", "edit", "rej", "held", "accuracy", "consistency");
    for f in &s.fields {
        let name = if f.human_field { format!("{} (by hand)", f.key) } else { f.key.clone() };
        println!("{:<34} {:>9} {:>5} {:>4} {:>4} {:>5} {:>5} {:>5} {:>4} {:>5} {:>9} {:>12}",
            name, format!("{}/{}", f.with_value, f.applicable_assets), f.known, f.unknown, f.not_applicable,
            f.proposed, f.approved, f.edited, f.rejected, f.held_proposals,
            if f.reviewed_ai > 0 { format!("{} n={}", pct(f.accuracy), f.reviewed_ai) } else { "—".into() },
            if f.consistency_pairs > 0 { format!("{} n={}", pct(f.consistency), f.consistency_pairs) } else { "—".into() });
    }
    println!("\nAccuracy = approved ÷ AI values a person reviewed. Consistency = agreement between repeated analyses. Small samples are indicative only.");
    Ok(())
}

fn cmd_validate(a: &Args) -> Result<()> {
    let store = Store::open(&a.folder(1)?)?;
    let inv = store.load_inventory()?;
    let profiles = store.load_profiles()?;
    let issues = inv.check(&profiles);
    if !issues.is_empty() {
        return Err(Error::Invalid(issues));
    }
    let present = inv.assets.iter().filter(|x| x.presence == Presence::Present).count();
    println!("Valid: {} asset(s) ({present} present), revision {}.", inv.assets.len(), inv.revision);
    Ok(())
}

fn cmd_hash(a: &Args) -> Result<()> {
    if a.pos.len() < 2 {
        return Err(Error::Usage("vas hash <file>...".into()));
    }
    let mut failed = false;
    for f in &a.pos[1..] {
        match hash(Path::new(f)) {
            Ok(h) => println!("{h}  {f}"),
            Err(e) => {
                eprintln!("{f}: {e}");
                failed = true;
            }
        }
    }
    if failed {
        Err(Error::Io("some files could not be read".into()))
    } else {
        Ok(())
    }
}

fn cmd_unlock(a: &Args) -> Result<()> {
    let store = Store::open(&a.folder(1)?)?;
    if store.unlock()? {
        println!("Lock removed.");
    } else {
        println!("There was no lock.");
    }
    Ok(())
}


// ---------------------------------------------------------------------------------------------
// Review page
// ---------------------------------------------------------------------------------------------

const REVIEW_HTML: &str = include_str!("review.html");

fn review_dir(store: &Store) -> PathBuf {
    store.dir.join("review")
}

fn render_review_page(store: &Store, server: Option<&str>) -> Result<String> {
    let inv = store.load_inventory()?;
    let profiles = store.load_profiles()?;
    let name = store.root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "folder".into());
    let data = reviewfile::page_data(&inv, &profiles, &name);
    // Safe inside <script>: no "</" can close the tag early.
    let data = serde_json::to_string(&data).expect("serializable").replace("</", "<\\/");
    let mode = match server {
        Some(t) => json!({"server": true, "token": t}).to_string(),
        None => json!({"server": false, "token": ""}).to_string(),
    };
    Ok(REVIEW_HTML
        .replace("/*__VAS_DATA__*/", &data)
        .replace("/*__VAS_MODE__*/{\"server\": false, \"token\": \"\"}", &mode))
}

fn cmd_review_page(a: &Args) -> Result<()> {
    let store = Store::open(&a.folder(1)?)?;
    let html = render_review_page(&store, None)?;
    fs::create_dir_all(review_dir(&store)).map_err(|e| Error::Io(e.to_string()))?;
    let out = review_dir(&store).join("index.html");
    write_atomic(&out, html.as_bytes())?;
    println!("Review page: {}", out.display());
    println!("Open it in a browser. Its \"Save review results\" button downloads a file; give that file to `vas review-import`.");
    Ok(())
}

fn content_type(path: &str) -> &'static str {
    match vas_core::ext_of(path).as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => "application/octet-stream",
    }
}

struct HttpRequest {
    method: String,
    path: String,
    query: String,
    host: String,
    body: Vec<u8>,
}

fn read_request(s: &mut std::net::TcpStream) -> Option<HttpRequest> {
    use std::io::Read;
    s.set_read_timeout(Some(std::time::Duration::from_secs(10))).ok()?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let head_end = loop {
        let n = s.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if buf.len() > 64 * 1024 {
            return None;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.to_string();
    let target = first.next()?.to_string();
    let (mut host, mut len) = (String::new(), 0usize);
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            match k.trim().to_ascii_lowercase().as_str() {
                "host" => host = v.trim().to_string(),
                "content-length" => len = v.trim().parse().unwrap_or(0),
                _ => {}
            }
        }
    }
    if len > 8 * 1024 * 1024 {
        return None;
    }
    let mut body = buf[head_end..].to_vec();
    while body.len() < len {
        let n = s.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(len);
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target, String::new()),
    };
    Some(HttpRequest { method, path, query, host, body })
}

fn respond(s: &mut std::net::TcpStream, status: &str, ctype: &str, body: &[u8]) {
    use std::io::Write;
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = s.write_all(head.as_bytes());
    let _ = s.write_all(body);
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn open_browser(url: &str) {
    #[cfg(windows)]
    let r = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(url).spawn();
    if r.is_err() {
        println!("Could not open a browser; open the address above yourself.");
    }
}

/// Serves the review page on 127.0.0.1 only. Every request must carry the random token in its
/// address and name this server as its host, so other pages and other machines cannot use it.
/// Serves only the page, the inventory's own images (looked up by asset id, never by path), and
/// the saved review file; the only write is `.vas/review/review.json`.
fn cmd_review_serve(a: &Args) -> Result<()> {
    let store = Store::open(&a.folder(1)?)?;
    let port: u16 = match a.values("--port").first() {
        Some(v) => v.parse().map_err(|_| Error::Usage(format!("--port {v} is not a port number")))?,
        None => 0,
    };
    let token = uuid::Uuid::new_v4().simple().to_string();
    let listener = std::net::TcpListener::bind(("127.0.0.1", port)).map_err(|e| Error::Io(format!("cannot listen on 127.0.0.1:{port}: {e}")))?;
    let port = listener.local_addr().map_err(|e| Error::Io(e.to_string()))?.port();
    let url = format!("http://127.0.0.1:{port}/?t={token}");
    let hosts = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    fs::create_dir_all(review_dir(&store)).map_err(|e| Error::Io(e.to_string()))?;
    let saved = review_dir(&store).join("review.json");
    let page = render_review_page(&store, Some(&token))?;
    let inv = store.load_inventory()?;
    println!("Review page (this PC only): {url}");
    println!("Decisions save automatically to {}", saved.display());
    println!("Stop with Ctrl+C.");
    if a.has("--open") {
        open_browser(&url);
    }
    for conn in listener.incoming() {
        let Ok(mut s) = conn else { continue };
        let Some(req) = read_request(&mut s) else { continue };
        if !hosts.contains(&req.host) {
            respond(&mut s, "403 Forbidden", "text/plain", b"wrong host");
            continue;
        }
        if !req.query.split('&').any(|kv| kv == format!("t={token}")) {
            respond(&mut s, "403 Forbidden", "text/plain", b"missing or wrong token");
            continue;
        }
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/") | ("GET", "/index.html") => {
                respond(&mut s, "200 OK", "text/html; charset=utf-8", page.as_bytes())
            }
            ("GET", p) if p.starts_with("/img/") => {
                let id = percent_decode(&p["/img/".len()..]);
                let file = inv
                    .asset(&id)
                    .and_then(|x| x.viewable_path().map(|v| v.to_string()))
                    .and_then(|rel| safe_join(&store.root, &rel).ok().map(|f| (rel, f)));
                match file.and_then(|(rel, f)| fs::read(f).ok().map(|b| (rel, b))) {
                    Some((rel, bytes)) => respond(&mut s, "200 OK", content_type(&rel), &bytes),
                    None => respond(&mut s, "404 Not Found", "text/plain", b"no such image"),
                }
            }
            ("GET", "/saved") => match fs::read(&saved) {
                Ok(b) => respond(&mut s, "200 OK", "application/json", &b),
                Err(_) => respond(&mut s, "200 OK", "application/json", b"null"),
            },
            ("POST", "/save") => match reviewfile::parse(&req.body) {
                Ok(_) => match write_atomic(&saved, &req.body) {
                    Ok(()) => respond(&mut s, "200 OK", "text/plain", b"saved"),
                    Err(e) => respond(&mut s, "500 Internal Server Error", "text/plain", e.to_string().as_bytes()),
                },
                Err(issues) => {
                    let msg = issues.iter().map(|i| i.to_string()).collect::<Vec<_>>().join("; ");
                    respond(&mut s, "400 Bad Request", "text/plain", msg.as_bytes())
                }
            },
            _ => respond(&mut s, "404 Not Found", "text/plain", b"not found"),
        }
    }
    Ok(())
}

fn cmd_review_import(a: &Args) -> Result<()> {
    let store = Store::open(&a.folder(1)?)?;
    let file = a.pos.get(2).map(PathBuf::from).unwrap_or_else(|| review_dir(&store).join("review.json"));
    let raw = fs::read(&file).map_err(|e| Error::Io(format!("cannot read {}: {e}", file.display())))?;
    let parsed = reviewfile::parse(&raw).map_err(Error::Invalid)?;
    let _lock = store.lock()?;
    let inv = store.load_inventory()?;
    let profiles = store.load_profiles()?;
    let read = inv.revision;
    let t = now();
    let (mut new_inv, out) = reviewfile::apply(&inv, &profiles, &parsed, &t)?;
    let changed = out.approved + out.corrected + out.rejected + out.set;
    if changed > 0 {
        store.save_inventory(&mut new_inv, read, &t)?;
    }
    store.append_log(json!({"kind": "review_import", "file": file.display().to_string(), "outcome": out}))?;
    if a.has("--json") {
        print_json(&out);
    } else {
        println!("Recorded: {} approved · {} corrected · {} rejected · {} set by you · {} unsure (left open) · {} already recorded",
            out.approved, out.corrected, out.rejected, out.set, out.unsure, out.unchanged);
    }
    Ok(())
}

fn main() -> ExitCode {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let a = Args::parse(raw);
    if a.has("--version") {
        println!("vas {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let r = match a.pos.first().map(String::as_str) {
        Some("profiles") => cmd_profiles(&a),
        Some("init") => cmd_init(&a),
        Some("scan") => cmd_scan(&a),
        Some("plan") => cmd_plan(&a),
        Some("guide") => cmd_guide(&a),
        Some("apply") => cmd_apply(&a),
        Some("review") => cmd_review(&a),
        Some("status") => cmd_status(&a),
        Some("validate") => cmd_validate(&a),
        Some("hash") => cmd_hash(&a),
        Some("unlock") => cmd_unlock(&a),
        Some("review-page") => cmd_review_page(&a),
        Some("review-serve") => cmd_review_serve(&a),
        Some("review-import") => cmd_review_import(&a),
        None | Some("help") => {
            print!("{HELP}");
            return ExitCode::SUCCESS;
        }
        Some(c) => Err(Error::Usage(format!("unknown command `{c}`; see `vas help`"))),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            let code = match &e {
                Error::Invalid(_) => 1,
                Error::Usage(_) => 2,
                Error::Busy(_) => 3,
                Error::Conflict(_) => 4,
                Error::Io(_) => 5,
            };
            if a.has("--json") {
                let (msg, issues) = match &e {
                    Error::Invalid(i) => (format!("{} problem(s); nothing was changed", i.len()), json!(i)),
                    _ => (e.to_string(), json!([])),
                };
                println!("{}", json!({"error": msg, "exit_code": code, "issues": issues}));
            } else {
                eprintln!("vas: {e}");
            }
            ExitCode::from(code)
        }
    }
}
