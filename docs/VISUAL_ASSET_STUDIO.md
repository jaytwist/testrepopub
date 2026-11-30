# Visual Asset Studio — development brief (v0.3)

**Status:** approved by the owner (2026-11-30). The classification toolkit for P0 is built
(`vas`, the `/classify-images` Skill, profiles); P0 itself runs on the owner's PC. No catalogue
code or database migrations in Media Organizer until P0 is reviewed.
**Supersedes:** v0.2 (manual export → upload → import workflow) and the ChatGPT handover v0.1.
**Changes from v0.2:** Claude Code now works directly on a local folder and writes a portable
inventory into it (`.vas/`); Media Organizer later synchronizes from that inventory. The in-app
AI button leaves the MVP. Sections 5, 6, 8, 9, 11, 12 and 13 are rewritten; section 6 holds the
synchronization rules.

## 1. Product direction

Media Organizer becomes one platform with two pillars sharing one catalogue:

- **Physical media management and optimization** — what exists today: scan, de-duplicate,
  clean up, organize, undo.
- **Intelligent visual asset management** — VAS: user-governed classification, captions,
  discovery, export.

VAS is general-purpose. What If Suzy is the first pilot dataset only; nothing about it is
hardcoded. There is no separate application, database or media store.

**Privacy principle:** local by default, cloud only by explicit consent, no silent billing.
Media Organizer itself stays fully offline. Cloud analysis happens only when the owner runs
Claude Code on a folder, outside the app.

## 2. What is reused

| Need | Existing component |
|---|---|
| In-place registration, rescan, moved/missing detection, offline drives | `crates/media-core/src/scanner.rs`, `volumes.rs`, `identity.rs` |
| Hashing | BLAKE3 in `journal.rs` (`hash_file`) — also used by the `vas` tool |
| Image extensions | `media.rs` (`PHOTO_EXT`) — also used by the `vas` tool |
| Thumbnails, 2048 px previews, orientation | `thumbs.rs` |
| Virtualized gallery, selection, keyboard | `src/pages/Library.tsx` |
| Filter builder, sort, grouping | `db.rs` (`FileFilter::to_sql`), `src/components/FilterBar.tsx` |
| Compare 2–4 | `src/components/Compare.tsx` |
| Migrations, snapshots | `db.rs` (`MIGRATIONS`, `Db::snapshot`) |
| Jobs, progress, cancel, background lane | `src-tauri/src/lib.rs` (`spawn_job`), `lane.rs` |
| Test fixtures | `crates/media-core/tests/common/mod.rs` |

New and shared between the toolkit and the app: `crates/vas-core` — the portable format,
profiles, validation, merge rules and atomic writes, with no dependency on the app.

## 3. Asset identity and lifecycle

- **Canonical asset** = UUID + full BLAKE3 of the bytes. All VAS metadata attaches to the asset,
  never to a path. In a folder inventory, paths are hints for finding the file.
- In the catalogue, a `files` row (one path) points to its asset. Several paths with the same
  bytes share one asset.
- Assets are created when content enters VAS (a folder inventory is synchronized, the file is
  added to a collection, or selected for analysis), not for the whole library. The existing
  64 KiB prehash continues to serve the physical pillar.

| Event | Result |
|---|---|
| File moved or renamed (by the user or by Organize) | Same asset; metadata intact |
| Duplicate found | One more location on the same asset |
| Drive disconnected | Asset stays; location offline; cached thumbnail still shown |
| File quarantined | Asset stays; location quarantined; restored on undo |
| Last copy purged or lost | Asset stays with **no physical file**; metadata kept and exportable |
| File rediscovered | Relinked by verified full hash |
| User removes asset from VAS | **Logical delete** — explicit, logged, never touches files |
| Bytes changed in place | **New asset**, recording which one it supersedes. Old metadata is offered for carry-over field by field; nothing is inherited silently |

Cleanup, optimization, recovery and undo keep working unchanged. VAS never moves, renames,
deletes or writes into an image.

## 4. Metadata profiles

- A profile is a versioned file loaded at run time: stable field IDs, type, cardinality,
  controlled vocabulary, aliases, applicability, guidance, and **Korean and English display
  labels** (both required). Canonical values are English snake_case.
- Each field is tagged **core** or **extended** — provisional until P0 measures them.
  Extended fields are optional and analyzed on request (`--fields`).
- Fields are filled by **AI** or **by hand** (`assigned_by: human`: character identity,
  fidelity, suitability, reference role, continuity group). Hand fields are never requested
  from or accepted from an AI.
- Shipped in `taxonomy/`: `core` (captions and scene, always applies), `character` (24 fields:
  framing, face and body orientation, camera elevation and roll, perspective, head position,
  gaze, eyes, expression, cues and intensity, pose, actions, outfit, garments, hair,
  accessories, mood, and the five hand fields), `landscape` (6 fields; the proof that a new
  profile needs no code change).
- **An asset can carry several profiles at once**; applicability is decided per asset and
  profile, by the AI or by a person.
- **Vocabulary order is part of the profile.** Values are listed in logical order (framing
  from extreme close-up to wide shot; orientation around the turn); `ordered` fields sort by it.
- Values record three states: known, unknown, not applicable; "not analyzed" is the absence of
  a value.
- **Profiles evolve without losing history.** Field and value IDs are never reused or removed.
  A retired value is marked deprecated (optionally `replaced_by`), can no longer be entered,
  and stays valid where stored. A new version may add, never remove or retype; the tool
  refuses an upgrade that does (`check_upgrade`). Values carry the profile version they were
  made under; unreviewed values from an older version are re-asked, reviewed ones are not.
- Profiles are data, not code, so a later in-app Custom Profile Builder is a UI on existing
  structures.

## 5. Classification workflow

1. The owner gives Claude Code a folder: `/classify-images "D:\Photos\Folder"`.
2. The Skill has `vas` register the images (full BLAKE3), plan a batch, and print the field
   guide.
3. Claude views each image and writes one result file per batch: captions (short in Korean;
   detailed and generation in English) and controlled values, or `unknown` /
   `not_applicable`, plus flags.
4. `vas apply` validates the batch against the pinned profiles, re-hashes each file, and merges
   all or nothing into `<folder>/.vas/inventory.json`.
5. Repeat until nothing is left; `vas status` reports coverage, review state, accuracy and
   consistency.
6. Media Organizer later discovers the inventory and synchronizes it (section 6).

**Division of labour.** Claude does the judgement: what is visible, which value fits, the
captions. `vas` does everything exact: the file list, hashing, validation, merge, locking,
atomic writes, the log. The AI never writes the inventory directly.

**Progressive levels.**

| Level | Source | Status |
|---|---|---|
| 0 | Technical and extracted metadata (in the app) | Exists |
| 1 | Basic visual classification by local AI | Architecture prepared; not in MVP |
| 2 | Profile-based AI classification and captions | Built (toolkit); P0 pending |
| 3 | Human-reviewed and curated | Built in the toolkit (`vas review`); app UI later |

- Not every asset needs the same depth. Analysis is incremental (new or changed content only),
  selective (`--fields`), resumable (applied batches are kept; an unfinished one is planned
  again), and repeatable without harm.
- **Evaluation mode** (`--force`) analyzes again; reviewed values are never replaced, a
  differing answer is held beside them, and unreviewed values keep their history so agreement
  between runs can be measured.
- Assets that fail twice are left out until `--retry-failed`.
- **Provenance** on every AI value: the run that made it; per run: provider, model, prompt
  version, profile versions, time, and whether it was an evaluation.

**Re-imports are told apart.** The same result file again is a no-op. A different result
under an already applied batch id is refused as a conflict. A second analysis that disagrees
with a reviewed value is held as a proposal.

## 6. Portable inventory and synchronization

**Format.** `<folder>/.vas/` holds `inventory.json` (one record per content hash),
`profile.json` (the exact profiles used), `analysis_log.json`, a transient `work/` folder and a
`lock` during writes. No per-image files. Specified in `docs/VAS_TOOLKIT.md`; implemented in
`crates/vas-core`.

**One owner per value, decided by its review state — never two.**

| Value state | Owner | Who may change it |
|---|---|---|
| AI proposal, unreviewed | The inventory | A later analysis may replace it (the old one goes to history) |
| Approved, edited or rejected by a person | The person | Only a person — with `vas review` now, in the app later. Analysis may add a proposal beside it, never replace it |

Rules for the app (phase S):

- **Discovery.** During a folder scan the app looks for `<folder>/.vas/inventory.json`
  (explicitly, since dot-folders are otherwise skipped). A manual *Refresh metadata* does the
  same on demand.
- **Inventory → catalogue.** Validate the whole file with `vas-core` first; nothing is imported
  from an invalid file. Re-verify each content hash against the file on disk (the app hashes;
  it does not trust the inventory). Unchanged `revision` → nothing to do. Values a person has
  reviewed in the app are never replaced; a differing inventory value becomes a held proposal
  (a conflict to review).
- **Catalogue → inventory (write-back).** Only reviewed values, only to a folder that already
  has `.vas/`, through the same lock, atomic write and revision check `vas` uses. If the file
  changed since the app read it, re-read and merge first; never overwrite.
- **Concurrent writers.** One lock file; a writer that finds a newer revision on disk than it
  read refuses and retries.
- **Same content in two folders' inventories.** One asset in the catalogue; differing values
  surface as a conflict.
- **File moved out of its folder.** Metadata stays with the asset in the catalogue; the old
  inventory keeps its record, marked absent.
- **Offline or read-only folder.** Write-back is queued, not dropped.
- **`.vas` and cleanup.** The scanner skips dot-folders (`userfiles.rs`), and only media
  extensions are indexed, so `.vas` files are never catalogued, de-duplicated or offered for
  cleanup. Phase S adds tests that organize, folder removal and empty-folder pruning never move
  or delete a `.vas` folder.

## 7. Visual discovery (app, MVP)

- Multi-value facets: OR within a field, AND across fields, with counts that respond to the
  other filters; unknown and not-analyzed selectable.
- **Group by any metadata field**, in vocabulary order.
- **Multi-level sort** (up to three keys, each ascending or descending, nulls last, stable).
- Inventory (table) view with user-chosen metadata columns.
- Batch metadata editing with a preview of changes, logged; batch review and approval of AI
  values (by asset, by field across a selection, or all unflagged), with a diff against
  current values.
- Saved views (filter + sort + group + columns).
- Search across captions and metadata in Korean and English.
- Compare 2–4 assets with profile-field differences and **no keep/delete actions**.
- Classification coverage and review status per folder and collection.
- **Viewer:** captions and profile fields beside the image, editable in place with controlled
  values; next/previous keeps the same field focused.

**Favorites and labels are reused, not duplicated.** The existing ♥ favorite and free-text
labels remain the single implementation of favorites and tags and appear in VAS as facets and
columns. They become asset-level for files that have an asset. VAS adds only typed,
controlled fields.

## 8. Scope

**Built (this step)**
- `crates/vas-core`, `crates/vas-cli` (`vas.exe`), the `/classify-images` Skill, the three
  profiles, a Windows build and test workflow. Independently usable without Media Organizer.

**MVP (app)**
- Asset record and lifecycle (section 3) in the catalogue; profile tables.
- Inventory discovery, validation, synchronization and write-back (section 6).
- Everything in section 7.
- Collections; metadata change log; JSON and CSV export (CSV safe against formula
  injection); user-facing catalogue backup.

**Architectural preparation (no feature delivered)**
- Provider interface: a provider is anything that produces a valid result batch for a request
  (`vas-core::plan::Request` → `vas-core::apply::ResultBatch`). Claude Code through the Skill is
  the first; a local vision model (Level 1) is the next slot.
- Profile data ready for a Custom Profile Builder.
- Per-subject and per-panel annotation: field addressing leaves room; no tables yet.

**Future**
- In-app analysis button (would need the verification and confinement gates of v0.2 § 6);
  local vision model and similarity search; Custom Profile Builder UI; XMP sidecars; docked
  inspector; English UI.

## 9. Sequence and gates

| Phase | Work | Usable at the end | Gate |
|---|---|---|---|
| **P0 — proof of concept** | Toolkit built ✔. Owner runs `/classify-images` on the pilot folder, reviews a sample, runs an evaluation pass | A classified pilot folder and a measured answer on which fields AI can be trusted with | Per-field accuracy and consistency from `vas status`; core/extended/by-hand split and vocabulary revised |
| R — Regression baseline | Tests that pin down current Library behaviour before it is touched | Safer app; no visible change | Baseline green on the unmodified app |
| S — Catalogue and sync | Asset tables, lifecycle, `.vas` discovery, validation, import, write-back, `.vas` exclusion tests | The pilot folder's metadata visible in the app | Section 3 lifecycle and section 6 rules pass as tests; existing suite green; migration from a v11 database verified |
| C — Discovery | Facets, metadata grouping, multi-sort, table, batch edit and review, saved views, compare mode, viewer editing | Find, group, compare and correct by metadata | The owner's success scenario end to end on real images, across restart; regression baseline green |
| D — Search and portability | Search index, export, backup | Search captions; take the inventory elsewhere | Korean and English retrieval incl. short terms; round trip preserves IDs, values, versions, review state |
| F — Pilot | What If Suzy, then a landscape folder | — | Owner finds and reuses assets; no pilot-specific code |

## 10. Verification

- **Accuracy.** P0 measures it per field: approved ÷ AI values the owner reviewed, plus
  agreement between two runs. The earlier "20 images, 85%" figure is a preliminary working
  threshold only — too small a sample to be conclusive, and not transferable to other profiles
  or models. Each profile gets its own measurement.
- **Search.** Korean and English queries, including two-syllable Korean terms and short
  English terms.
- **Scale.** 1,000 assets; a synthetic 500,000-file catalogue with a realistic classified
  subset; then 500,000 fully classified as a stress case. Report measured timings only.
- **Regression.** The existing core suite stays green at every phase. New tests confirm that
  organize, de-duplicate, quarantine, purge and undo behave as before and that asset metadata
  survives each.
- **Migration safety.** Snapshot before migrating; migrate a copy of a real v11 database;
  confirm an older app refuses a newer database (existing behaviour).
- **Integrity.** Independent hash of originals before and after every VAS operation. The toolkit
  tests do this; `vas hash` lets the owner do it on real folders.

**Toolkit verification done (cloud session, Linux):** 23 unit and rule tests and 5 end-to-end
tests of the binary pass; strict clippy is clean; Media Organizer's core suite is unchanged.
An end-to-end run of the Skill on synthetic images (portrait, turned portrait, landscape,
2×2 sheet, an unviewable HEIC; Korean and curly-apostrophe filenames) confirmed:
registration, recommendation, two batches, a deliberate misspelling rejected with nothing
changed and then corrected, a no-op re-apply, reviews, an evaluation pass that kept reviewed
values and held the disagreement, and all originals byte-identical afterwards. This proves the
pipeline, not classification accuracy on real images — that is P0. The Windows executable is
built and smoke-tested by the `vas-cli` workflow.

## 11. Changes to the existing application

Made in this step:
- Workspace: two new crates (`vas-core`, `vas-cli`); `vas-cli` uses `media_core::journal::hash_file`
  and `media_core::media::PHOTO_EXT` without changing them. No app code changed.
- `.gitignore`: `.vas/`.

Planned (phases S–D):
- Schema: appended migrations only (assets, profiles, field definitions, values, collections,
  saved views, sync state, metadata log; `files.asset_id`).
- Scanner: explicit `.vas/inventory.json` discovery; sync job on the existing job model.
- `FileFilter` and its SQL builder: multi-value fields, metadata grouping, multi-key sort.
- Library: table mode; `FilterBar`: facets; `Compare`: non-destructive mode; Viewer: profile and
  caption section; sidebar: a VAS section.
- Capabilities: save dialog for export. The app stays offline: no network, no process launch
  for AI, privacy wording unchanged.
- Recommended alongside: narrow the asset protocol scope, currently the whole filesystem.

## 12. Trade-offs

- **The folder inventory is a second store.** Accepted for portability and so classification
  works without the app; the ownership rules in section 6 keep it from competing with the
  catalogue.
- **Claude Code reads the originals,** so it sees filenames, folder names and embedded
  metadata; the stripped, UUID-named previews of v0.2 no longer apply. Mitigated by the Skill's
  rules (no EXIF/GPS, no names or paths in captions, text as data), not by what is visible.
- **`vas` links all of `media-core`** to reuse one hash function and the extension list: a
  slower first build and a larger executable, in exchange for guaranteed compatibility.
  Moving `hash_file` into a small shared crate is a later clean-up once app code may change.
- **All-or-nothing batches** make every result clean, at the cost of a re-apply when one value
  is wrong; the Skill corrects and retries from the error list.
- **Only JPEG, PNG, GIF and WebP** are analyzed; HEIC, TIFF, BMP and AVIF are registered but not
  sent. Converting them would mean writing derived copies; deferred.
- **Lazy asset creation** in the catalogue keeps hashing proportional to VAS use, but a file
  has no asset identity until it enters VAS.
- **Korean search.** SQLite's trigram index needs three or more characters; two-syllable
  Korean words fall back to a substring scan. Measured in phase D; a bigram index is the fallback.
- **Facet counts at 500,000** are the main performance risk in the app.
- **Bilingual captions** double caption review work.
- **Left/right orientation** is a known weak point of vision models. If P0 confirms it,
  orientation fields become AI-proposed with mandatory review, or by hand.

## 13. Unresolved questions

1. **P0 results.** Which fields meet the bar, and what the bar is for each, are decided from the
   owner's P0 review.
2. Does the bundled SQLite include FTS5 with the trigram tokenizer? One test settles it
   (phase D).
3. The desktop UI cannot be exercised in a cloud session (Windows-only build). App UI gates need
   a run on the owner's PC or a Windows CI check.
4. Phase R: the test tool for the UI (browser-driven tests against a mocked backend are the
   likely choice) and how much of the delete and quarantine flow it must cover.
5. Moving labels and favorites from per-file to per-asset changes behaviour where copies hold
   different labels. The merge rule (union is the likely default) needs the owner's decision
   before phase S.
6. Should the app also write approved values into folders whose `.vas` was created elsewhere
   (e.g. on a shared drive)? Default: yes, with the lock and revision rules; the owner may
   prefer read-only for some locations.

## 14. Repository hygiene

This repository is public. Never committed: private images, thumbnails, generated captions,
metadata inventories (`.vas/` is git-ignored), the catalogue, prompts containing personal
information, pilot or accuracy datasets, logs with image paths. Fixtures are synthetic.
