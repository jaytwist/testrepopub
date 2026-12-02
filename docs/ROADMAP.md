# Visual Asset Studio — roadmap beyond P0

**Version:** 1.0 · **Date:** 2026-12-02 · **Status:** proposed; each phase starts only after the
owner approves the previous gate.
**Read with:** `docs/VISUAL_ASSET_STUDIO.md` (brief v0.3: rules for identity, profiles and sync),
`docs/HANDOVER.md` (running P0), `docs/VAS_TOOLKIT.md` (the `vas` tool).

---

## 1. Where we are

| Done | State |
|---|---|
| Brief v0.3 approved: VAS is a module of Media Organizer, local-first, portable `.vas` inventory | ✔ |
| Toolkit: `vas-core` (format, profiles, validation, merge, review import), `vas.exe`, profiles `core` / `character` / `landscape` | ✔ 30 tests, Linux + Windows CI |
| Skills: `classify-images`, `vas-p0`; local review page (`vas review-serve`) | ✔ untested end to end on Windows |
| Delivery: portable zip built on Windows, attached to the draft release `portable-latest` | ✔ |
| **P0 on real pilot images** | ▶ next, run locally by the owner |
| Media Organizer app changes | none yet: the app shows nothing new |

## 2. The path in one view

```text
P0  real-image proof ──► G0 decision gate ──► P1 pilot set complete (toolkit only)
                                   │
                                   ▼
R   regression baseline of today's app  (safety net, no visible change)
                                   │
                                   ▼
S1  catalogue foundation (assets + metadata tables, migrations)
S2  .vas discovery, validation, import, write-back          ──► M1 "Captions in the app"
V1  viewer: captions + fields, read-only, filter by one field ──┘   (first visible milestone)
                                   │
                                   ▼
C1  facets  ─► C2 group/sort by fields ─► C3 table + saved views ─► C4 edit, review, compare
                                   │                                    ──► M2 "Find and compare"
                                   ▼
D   search (Korean/English), export JSON/CSV, backup           ──► M3 "Portable and searchable"
E   scale: 500 000-file catalogue measured and tuned
F   second profile (landscape), pilot sign-off, installer release ──► M4 "VAS 1.0 in the app"
                                   │
                                   ▼
Later: local vision model · profile builder UI · in-app analysis · XMP · English UI
```

Each milestone (M1–M4) ends with a portable zip the owner can run. Every phase keeps Media
Organizer's existing features working (phase R guards that).

---

## 3. Phases

Sizes are relative effort — **S** a short session, **M** a few sessions, **L** a week or more of
sessions — and are estimates, not commitments. Each phase lists what the owner must decide.

### G0 — decision gate after P0 (S) · *owner + Claude*

**Input:** the P0 report (summary and per-field table; no images).

**Decisions per field** (from accuracy and consistency, read as indicative at this sample size):

| Result | Treatment |
|---|---|
| accuracy ≥ 85% and consistency ≥ 80% | **automatic**, reviewed by sample |
| one of the two below that | **AI proposes, person must review** before it counts |
| both well below | **by hand**, or drop from the profile |

**Outputs**
- `character` profile **v1.1** (and `core` if needed): vocabulary changes from the corrections
  (merge values that were confused, add missing ones, clearer guidance), the final core/extended
  split, per-field "review required" flags. IDs are never removed; retired values are deprecated.
- A field-policy table recorded in the brief.
- Toolkit fixes for anything P0 found (the `vas-p0` procedure has never run end to end).

**Gate:** owner approves the profile changes and the field policy.

### P1 — complete the pilot set (S–M) · *toolkit only, no app change*

- Upgrade the pilot inventory to the v1.1 profiles (`vas init --profile` upgrade path); re-ask
  only outdated or new fields.
- Classify the rest of the pilot images, if P0 used a subset, and any agreed extra folders.
- Owner reviews on the review page; character identity filled in by the owner.
- **Gate:** the pilot folder is fully classified and reviewed; `vas validate` passes. This
  becomes the real dataset for every later phase.

### R — regression baseline (M) · *no visible change*

**Why first:** `Library.tsx` (1 166 lines) has no UI tests, and the cleanup / quarantine / undo
workflows are the app's core value. VAS changes touch the Library, filters, viewer and compare.

**Work**
- UI tests with Playwright against the Vite frontend, with the Tauri `invoke` layer mocked by
  recorded fixtures (`src/api.ts` is the single entry point, so one mock covers all calls). Cover:
  grid paging, filter chips, sort, group, selection (click / shift / box), viewer open and
  navigation, compare, and the delete → quarantine → undo flow.
- Rust tests in `crates/media-core/tests` proving that organize, duplicate removal, folder
  removal and empty-folder pruning **never move or delete a `.vas` folder**. The scanner already
  skips dot-folders (`userfiles.rs`), but organize and pruning have no such test.
- Add both to CI (`ci.yml`) for pushes to the working branch.

**Gate:** baseline green on the unchanged app; the `.vas`-safety tests pass.

### S1 — catalogue foundation (M) · *app core, no UI yet*

**Data model:** new migrations appended to `MIGRATIONS` in `crates/media-core/src/db.rs`
(currently 11); never edit released steps.

| Table | Content |
|---|---|
| `assets` | asset id (the UUID from `.vas`), full BLAKE3, bytes, created, status (active / logically deleted) |
| `files.asset_id` | link from each path to its asset (several paths, one asset) |
| `vas_profiles` | pinned profile JSON per id + version |
| `asset_values` | asset, key, state, value JSON, source, review, profile version, run, time — one current row per asset + key |
| `asset_value_history` | proposals and superseded values |
| `asset_applicability` | asset, profile, applies, source, review |
| `vas_runs` | run provenance (provider, model, prompt version, profiles) |
| `vas_inventories` | folder (volume + relative path), last imported revision, last seen, write-back queue |
| `meta_log` | every metadata change: who, what, before, after, when |

**Code**
- `media-core` depends on `vas-core` (already light and app-independent) for profiles,
  validation and merge rules, so the tool and the app apply identical rules.
- Lazy asset creation: a file gets an asset when it enters VAS (imported from `.vas`, added to a
  collection, or selected for analysis), using full BLAKE3 from `journal::hash_file`.
- Lifecycle hooks into existing code: `identity::apply_move` / `apply_copy` keep `asset_id`;
  changed bytes in `scanner.rs` give a new asset with `supersedes`; quarantine and purge mark the
  location, never the asset; relink by verified hash.
- Automatic DB snapshot before the migration (existing `Db::snapshot`).

**Gate:** brief §3 lifecycle table passes as tests; migration of a copy of a real v11 database
verified; an older app refuses the newer database (existing behaviour); regression baseline green.

### S2 — `.vas` discovery and synchronization (M–L)

Rules: brief §6 (one owner per value, decided by review state).

- **Discovery:** during folder scans (`scanner::scan_source`), look explicitly for
  `<folder>/.vas/inventory.json`; plus a manual **Refresh metadata** action.
- **Import** as a background job (`spawn_job`): validate the whole file with `vas-core`, hash
  the files independently, skip if the revision is unchanged, import proposals, never override a
  value reviewed in the app (a differing one becomes a held proposal / conflict).
- **Write-back:** values reviewed in the app are written into the folder's `.vas` with the same
  lock + revision + atomic write as `vas`; queued while a drive is offline or read-only.
- **Labels and favorites become per asset** for files that have an asset (fixes today's drift
  between copies). *Owner decision:* merge rule for copies that disagree (recommended: union).
- **Gate:** sync rules pass as tests (no-op re-import, conflict held, write-back round trip,
  offline queue, two folders with the same content); pilot inventory imports cleanly.

### V1 — viewer shows the metadata (S–M) · ships **M1 "Captions in the app"**

- `Viewer.tsx` info panel (340 px): captions (Korean short, English detailed), profile fields
  with bilingual labels in vocabulary order, review state, provenance on hover.
- A first filter: one metadata field in `FilterBar.tsx`'s detailed panel (single value), to prove
  the query path end to end.
- Korean UI strings, consistent with the app.
- **Gate (owner, on the PC):** open the pilot folder in Media Organizer, see captions and fields
  for every pilot image, filter by one field. Portable zip delivered.

### C1 — faceted filtering (M)

- Extend `FileFilter` (`db.rs`) with `meta: Vec<{key, values[], include_unknown, include_unanalyzed}>`;
  SQL `EXISTS` subqueries on `asset_values`; OR within a field, AND across fields.
- New command `facet_counts(filter, keys)`: counts that respond to the other active filters.
  Today's `filter_options` / `label_counts` are global.
- `FilterBar.tsx`: a "Metadata" section per profile; multi-select chips; counts; unknown and
  not-analyzed selectable; clear-all.
- **Gate:** the owner's scenario, "Character › close-up › three-quarter view › soft smile ›
  approved", returns the right images; counts match a direct query; under 300 ms on 10 000 assets
  (measured).

### C2 — group and sort by metadata (M)

- `GroupBy` gains `field:<key>`, with groups in **vocabulary order** (from the profile, not A–Z),
  plus "unknown" and "not analyzed" groups. Wires into `group_summary` and Library group headers.
- Multi-level sort, up to 3 keys, each ascending or descending, nulls last, stable tie-break by id;
  vocabulary-ordered fields sort by profile order.
- **Gate:** grouping by framing shows extreme close-up → wide shot in order; sort is deterministic
  across reloads.

### C3 — inventory table and saved views (M) · ships **M2 "Find and compare"** with C4

- A table mode in the Library toolbar using `TableVirtuoso` (already in `react-virtuoso`): the
  user picks the columns (file, caption, any field, review state), sorts by clicking headers, and
  selection is shared with the grid.
- Saved views = filter + sort + group + columns, stored like today's `LibraryPreset`, listed in
  the sidebar.

### C4 — edit, review and compare in the app (M–L)

- **Viewer editing:** controlled-value pickers; ✓ / ✗ / ? like the review page; next/previous
  keeps the focused field; keyboard driven.
- **Batch:** apply a value or a review decision to a selection, with a preview of changes;
  everything logged in `meta_log`. Reuses `vas-core`'s review rules (the same code as
  `vas review-import`).
- **Review queue:** "Needs review" as a sidebar entry (AI values not yet reviewed, conflicts, held
  proposals).
- **Compare:** a non-destructive mode of `Compare.tsx` (2–4 images): no keep/delete buttons, a
  row per profile field with differences highlighted, independent zoom.
- Collections: manual, plus smart = saved view; membership can overlap.
- **Gate (owner):** the success scenario from the original brief, end to end on real images,
  across a restart; regression baseline still green.

### D — search, export, backup (M) · ships **M3 "Portable and searchable"**

- **Search:** SQLite FTS5 over captions and field labels (Korean and English, including aliases).
  First test whether the bundled SQLite has FTS5 with the `trigram` tokenizer. Two-syllable Korean
  queries are shorter than a trigram, so they fall back to a substring scan; measure it, and add a
  bigram index only if it's too slow.
- **Export:** JSON (full, with provenance and profile versions) and CSV (selected columns;
  formula-injection safe: cells starting with `= + - @` are prefixed); scope = selection,
  filter or all. Optional copy of the image files to a chosen folder, with collision handling.
  Uses a save dialog; no silent overwrite.
- **Backup:** catalogue + profiles in one file; a restore test.
- **Gate:** Korean and English retrieval tests pass (including short terms); an export → re-import
  round trip preserves IDs, values, versions and review states.

### E — scale (M)

- Synthetic catalogue of 500 000 files: a realistic classified subset (≈20 000), then a stress
  case with all classified. Measure facet counts, grouped grid paging, search and import.
- Fix with indexes on `asset_values(key, value)` and `(asset_id)`, counts computed per open facet,
  and caching. Report measured numbers only.
- **Gate:** agreed time targets met on the owner-class hardware (Windows CI as the proxy).

### F — second profile, sign-off, release (S–M) · ships **M4 "VAS 1.0 in the app"**

- Classify and review a landscape folder with the `landscape` profile, proving a new profile
  needs no code change.
- Pilot sign-off: the owner finds and reuses assets; no pilot-specific code anywhere.
- Release v0.3.0 through the existing `release.yml` (signed installer, auto-update). *Owner
  decision:* publish or keep portable-only.

---

## 4. Later (separate decisions)

| Item | What it adds | Precondition |
|---|---|---|
| Local vision model (Level 1) | coarse classification offline (e.g. people / landscape / object, style), no cloud | model licence check; CPU/GPU benchmark on the owner's PC; fits the existing ONNX Runtime already shipped for faces |
| Similarity search | "more like this" via local image embeddings | same runtime; index size at 500 000 |
| Profile builder UI | create and edit profiles in the app | profiles are already data; UI only |
| In-app "Analyze" button | runs Claude Code from the app | v0.2 §6 gates: verified billing route, terms, enforced folder confinement; changes the app's offline promise, so needs explicit owner approval |
| XMP sidecars | interoperability with Lightroom and others | opt-in; never written into originals |
| English UI | wider use | an i18n layer; today all strings are hardcoded Korean |
| Per-subject and per-panel annotation | regions on multi-person images and character sheets | after M4; the data model leaves room |

## 5. Dependencies and parallel work

- **R** must finish before C1–C4 touch the Library. S1 and S2 can start in parallel with R
  (core code, no UI).
- **S1 → S2 → V1** are strictly sequential.
- **D** search needs S1; export needs C3's column model. **E** runs after C2, when the query
  shapes are final.
- The toolkit (`vas`, skills) keeps working on its own throughout. The owner can classify more
  folders at any time, and later phases import them.

## 6. Owner decisions needed, and when

| # | Decision | Needed before | Recommendation |
|---|---|---|---|
| 1 | Field policy and vocabulary v1.1 | P1 | from P0 data |
| 2 | Merge rule for labels and favorites across copies | S2 | union |
| 3 | Write approved values back into `.vas` on all drives, or read-only on some | S2 | write back everywhere, with lock + revision |
| 4 | UI test approach for R (mocked-backend Playwright) | R | as proposed |
| 5 | Performance targets for 500 000 files | E | facet counts under 1 s, grid page under 200 ms |
| 6 | Publish v0.3.0 as an installer release, or portable only | F | publish after the M4 sign-off |
| 7 | Any "Later" item | after M4 | local vision model first |

## 7. Risks and mitigations

| Risk | Mitigation |
|---|---|
| P0 accuracy too low on key fields (left/right especially) | G0 moves them to mandatory review or by hand; the app still works with human values |
| Changes break cleanup / quarantine / undo | phase R baseline in CI; no Library change before it is green |
| Two stores (`.vas` and catalogue) drift | brief §6 ownership rules, revision checks, conflict queue; tested in S2 |
| Migration damages an existing library | automatic snapshot; migrate a copy of a real v11 DB first; append-only migrations |
| Slow facets at 500 000 files | phase E measurement and indexes; per-facet lazy counts |
| Korean short-term search | substring fallback, measured; bigram index if needed |
| Subscription limits during large classification runs | batches are resumable; incremental analysis only re-asks what is missing |
| Desktop UI can't be exercised from the cloud session | Windows CI builds; the owner checks each milestone zip; UI tests in R |
| Private data reaching the public repository | `.vas/` git-ignored; synthetic fixtures only; checks before every commit |

## 8. How each phase is run

1. Claude proposes the phase plan (scope, files, tests, gate); the owner approves.
2. Work on the branch; the Windows build and tests run in CI; each milestone zip is attached to
   the draft release and sent with its SHA-256.
3. The owner checks the milestone gate on the PC. Claude asks only for material decisions (the
   table in §6), never for routine technical steps.
4. Brief and roadmap are updated after each gate with actual results, not plans.
