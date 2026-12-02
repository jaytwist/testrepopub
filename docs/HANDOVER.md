# Handover — Visual Asset Studio P0, for a local Claude Code session

**Date:** 2026-12-01 · **From:** the cloud session that built the toolkit · **To:** Claude Code
running locally on the owner's Windows PC (Primenovator).

---

## 0. Paste this into the local Claude Code session

> Read `HANDOVER.md` (this file) completely. Then run P0 for me on
> `C:\Users\Jay\WhatifSuzy\data` using the `/vas-p0` skill. Do every technical step yourself;
> ask me only to confirm the profiles, to review on the page, and before installing anything.
> Never change the original folder. When it is finished, show me the report.

Start Claude Code on the folder **`MediaOrganizer-portable\vas`** (from the zip below), so both
skills load automatically. If the session started somewhere else, read the skills directly from
`<vas folder>\.claude\skills\vas-p0\SKILL.md` and `…\classify-images\SKILL.md`.

---

## 1. What this is

**Media Organizer** is the owner's Windows desktop app (Tauri 2, Rust, React, SQLite; Korean UI).
It finds, de-duplicates and organizes photos across drives. It is fully offline.

**Visual Asset Studio (VAS)** is being added to it: user-defined, controlled metadata profiles
and AI captions for images, then searching, filtering, grouping and comparing by them. What If
Suzy (a character image set) is only the first pilot dataset; nothing may be hardcoded for it.

**Current step: P0**, a proof of concept on real pilot images. It answers:
1. Does the workflow (folder → analysis → inventory → review) run cleanly on this PC?
2. Are the original files left untouched?
3. How accurate is each field, especially left/right directions, expressions and Korean captions?
4. How consistent are two analyses of the same images?

P0's result decides the final core/extended/by-hand split of the fields. App integration
comes after P0 and is **not built yet**. The app shows nothing new; that is expected.

## 2. Owner's decisions (binding)

- **Workflow:** the owner gives a folder path; Claude does everything; the owner reviews
  visually. **Never ask the owner to type commands** you can run yourself.
- **Originals:** never modify, move, rename or delete original images. Work on a copy.
- **Inventory:** portable, inside the classified folder in `.vas\` (`inventory.json`,
  `profile.json`, `analysis_log.json`). No per-image caption files.
- **Identity:** full BLAKE3 of the bytes, computed by `vas.exe`, which uses Media Organizer's own
  hash function.
- **Captions:** short caption in **Korean**; detailed and generation captions in **English**.
- **Human-reviewed values win.** A reviewed value is never overwritten by later analysis; a
  differing AI answer is kept beside it.
- **Privacy:** local by default; cloud only by explicit consent; no silent billing. Viewing
  images in this Claude Code session sends them to Anthropic under the owner's own account and
  limits. Say so once before the first image. No paid API, no other AI service.
- **Media Organizer stays offline** and does not call any of this.
- **Keep private data out of git:** no images, thumbnails, captions, inventories, `.vas\`
  folders, review files, reports or logs with image paths go into the repository. It is public.

## 3. What is on the PC

The owner has `MediaOrganizer-portable.zip`, build **e5cc02b**, SHA-256
`942de3b73cacc67f90ccbdb51fb3bc6409b536aaf013d42041d64022e61b6c74`. Unzipped, normally in
`C:\Users\Jay\Downloads\MediaOrganizer-portable\`:

```text
MediaOrganizer-portable\
  Media Organizer.exe, ffmpeg.exe, ffprobe.exe, ai\    the app (unchanged, v0.2.0)
  VERSION.txt                                          "Media Organizer 0.2.0 - commit e5cc02b…"
  vas\vas.exe                                          the toolkit CLI (v0.1.0)
  vas\.claude\skills\vas-p0\SKILL.md                   the P0 procedure (14 steps)
  vas\.claude\skills\classify-images\SKILL.md          how to classify images
  vas\taxonomy\core.v1.json, character.v1.json, landscape.v1.json
  vas\README.md                                        toolkit guide
```

- **Pilot folder:** `C:\Users\Jay\WhatifSuzy\data`. Expected: about 16 images (15
  `grok-image-*.jpg` and `Suzy’s Warm Character Dossier.png`, a multi-panel character sheet).
  Not verified from the cloud side; count them yourself.
- **Test copy** (the skill creates it): `C:\Users\Jay\WhatifSuzy\data-VAS-P0`.
- **Not reachable from the cloud session:** the PC does not offer folders to cloud sessions,
  which is why this runs locally.

## 4. How to run P0

Follow `vas-p0\SKILL.md` exactly. In short:

| # | Step | You do | Owner does |
|---|---|---|---|
| 1 | Find `vas.exe`; `vas --version` | ✓ | — |
| 2 | Skills are loaded when started in `vas\`; otherwise ask before copying them to `%USERPROFILE%\.claude\skills` | ✓ | approve install, if asked |
| 3 | Test copy with `robocopy` (images only, timestamps kept; exit code < 8 = success) | ✓ | — |
| 4 | `vas hash` of source and copy → `.vas\p0\*-before.txt` | ✓ | — |
| 5 | `vas scan <copy> --dry-run --recursive` | ✓ | — |
| 6 | View ≤ 4 images, recommend profiles (expect `core` + `character`), `vas init`, `vas scan`, then classify batch by batch | ✓ | confirm profiles |
| 7 | `vas validate`, save `vas status --json` | ✓ | — |
| 8–10 | Run `vas review-serve <copy> --open` in the background → the owner reviews in the browser → `vas review-import <copy>` | ✓ | review, say "done" |
| 11 | Second pass (`--force`, evaluation mode) | ✓ | — |
| 12 | Re-hash source and copy; must be identical | ✓ | — |
| 13 | Rename, duplicate, missing and restored, interrupted batch, stale lock, bad result: on the copy only | ✓ | — |
| 14 | `<copy>\.vas\p0\P0-report.html`, then open it | ✓ | read it |

**Classification loop** (from `classify-images`): `vas guide` once → repeat `vas plan --json` →
view each `item.file` → write the result JSON to the `result_file` path → `vas apply … --json`.
If apply exits 1, fix exactly the listed issues and apply again (at most two corrections). The
format and rules are in `classify-images\SKILL.md`. Use only value IDs from `vas guide`, spelled
exactly. Left/right is the **viewer's**. A multi-panel sheet is `core.image_layout = multi_panel`,
with per-subject fields `not_applicable` and the flag `multi_panel`. Never guess identity:
`character.character_id` and the other "by hand" fields are the owner's.

**Review page.** `vas review-serve` serves only on `127.0.0.1`, with a random key in the address.
It is local, not an internet service. It prints the address; `--open` opens the browser. It runs
until stopped, so start it in the background and stop it after the import. Decisions autosave
to `<copy>\.vas\review\review.json`. If the browser doesn't open, give the owner the printed
address.

## 5. `vas` reference

| Command | |
|---|---|
| `vas profiles` / `vas profiles show <id>` | Built-in profiles |
| `vas init <folder> --profile <id>… [--recursive]` | Create the inventory (core always included) |
| `vas scan <folder> [--dry-run] [--json]` | Register images; report new / changed / moved / copies / missing / back again |
| `vas plan <folder> [--fields …] [--limit N] [--force] [--retry-failed] [--dry-run] [--json]` | Next batch, or the scope |
| `vas guide <folder>` | Field definitions and vocabularies |
| `vas apply <folder> <result.json> [--json]` | Validate and merge, all or nothing |
| `vas review <folder> <asset\|path> <key> <action>` | approve, reject, `set=<v>`, unknown, not_applicable, `accept=<n>`, applies, not_applies |
| `vas review-serve <folder> [--open] [--port N]` · `vas review-page <folder>` | The review page |
| `vas review-import <folder> [file]` | Record the page's decisions |
| `vas status <folder> [--json]` · `vas validate <folder>` | Report · full check |
| `vas hash <file>…` | BLAKE3, as Media Organizer computes it |
| `vas unlock <folder>` | Remove a stale lock |

Exit codes: 0 ok · 1 rejected (nothing changed) · 2 usage · 3 locked · 4 changed underneath · 5 I/O.
Claude Code can view JPEG, PNG, GIF and WebP. HEIC, TIFF, BMP and AVIF are registered but reported
"not viewable" and never sent.

## 6. What has and hasn't been tested

**Tested:**
- 30 automated tests of the toolkit, on Linux and on Windows CI. They cover every rejection rule,
  locked values surviving re-analysis, moves, copies, edits in place, missing and restored files,
  Unicode and curly-apostrophe paths, and review import idempotency. The review server's
  protections are covered too: key, host check, no path escape.
- Media Organizer's own core test suite on Windows, before every build.
- A manual end-to-end run on synthetic images in the cloud (Linux), plus the review page in a real
  headless browser: decisions autosaved, restored after a reload, imported, and a re-import
  changed nothing.

**Not yet tested — watch for these:**
- **The `vas-p0` procedure end to end.** Each command in it is tested, but the procedure has never
  run as a whole, and never on Windows by Claude Code.
- `robocopy` options, launching `review-serve` in the background from the local session, and
  `--open` in the owner's browser. All untested on this PC.
- Real-image accuracy. That is what P0 measures.

If a step misbehaves, work around it safely, record it in the report under "Problems", and don't
retry the same thing more than twice.

## 7. The plan beyond P0

The full plan is in **`docs/ROADMAP.md`**. In short:

1. **G0 decision gate:** from the P0 report, each field becomes automatic, AI-with-mandatory-review,
   or by hand; the vocabulary is revised as profile v1.1.
2. **P1:** finish classifying and reviewing the pilot set with v1.1 (toolkit only).
3. **R:** a regression safety net for today's app (UI tests, and tests that cleanup never touches `.vas`).
4. **S1–S2:** the app's catalogue learns assets and metadata, and imports and syncs `.vas` inventories.
5. **V1 → M1 "Captions in the app":** the viewer shows captions and fields; filter by one field.
6. **C1–C4 → M2 "Find and compare":** facets with live counts, group and multi-sort by fields, table
   view, saved views, editing and batch review in the app, non-destructive compare, collections.
7. **D → M3:** Korean/English search, JSON/CSV export, backup.
8. **E:** measured and tuned at 500 000 files.
9. **F → M4 "VAS 1.0 in the app":** a landscape folder proves a second profile; pilot sign-off; installer release if approved.

Each milestone ships as a portable zip.

## 8. What to hand back

Give the owner the report path, `<copy>\.vas\p0\P0-report.html`. The owner sends the cloud
session the report's summary and the per-field table (`vas status`); these contain no images.
Use them to:
1. set each field to automatic, AI-with-mandatory-review, or by hand;
2. revise vocabularies from the corrections, as new profile versions (never removing IDs);
3. then plan the app side (brief phases R, S, C: regression baseline, catalogue + sync, discovery UI).

## 9. Where the source and documents are

- Repository: `github.com/jaytwist/testrepopub`, branch `claude/vigilant-carson-8e00oo`.
  The local session doesn't need it for P0.
- `docs/ROADMAP.md`: the plan beyond P0: phases, gates, decisions, risks.
- `docs/VISUAL_ASSET_STUDIO.md`: the development brief (v0.3): product direction, identity
  and lifecycle rules, sync rules between `.vas` and the app catalogue, phases.
- `docs/VAS_TOOLKIT.md`: the toolkit guide (also `vas\README.md` in the zip).
- Code: `crates/vas-core` (format, profiles, validation, merge, review import, page data),
  `crates/vas-cli` (the `vas` binary and `review.html`), `taxonomy/`, `.claude/skills/`.
- Builds: the `portable` workflow attaches each zip to the **draft** release `portable-latest`.
  It stays a draft, with no tag, and the app's auto-updater never sees it.

## 10. Open questions for the owner (not needed for P0)

1. Merge rule when copies of a photo hold different labels or favorites, once labels become
   per-asset (likely default: union).
2. Should the app write approved values back into `.vas` folders on shared drives, or only read them?
3. Test tool for the Library UI regression baseline (phase R).
