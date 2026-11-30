# Visual Asset Studio — development brief (v0.2)

**Status:** approved by the owner (2026-11-30); implementation not started. Next approved activity: P0. No application code or database migrations until then. **Supersedes:** ChatGPT handover v0.1.
**Basis:** read-only review of the code at commit `e0fc038`. The app was not built or run for this review.

## 1. Product direction

Media Organizer becomes one platform with two pillars sharing one catalogue:

- **Physical media management and optimization** — what exists today: scan, de-duplicate, clean up, organize, undo.
- **Intelligent visual asset management** — VAS: user-governed classification, captions, discovery, export.

VAS is general-purpose. What If Suzy is the first pilot dataset only; nothing about it is hardcoded. There is no separate application, database or media store.

**Privacy principle:** local by default, cloud only by explicit consent, no silent billing.

## 2. What is reused

| Need | Existing component |
|---|---|
| In-place registration, rescan, moved/missing detection, offline drives | `crates/media-core/src/scanner.rs`, `volumes.rs`, `identity.rs` |
| Hashing | BLAKE3 in `journal.rs` (`hash_file`, `prehash_file`) |
| Thumbnails, 2048 px previews, orientation | `thumbs.rs` |
| Virtualized gallery, selection, keyboard | `src/pages/Library.tsx` |
| Filter builder, sort, grouping | `db.rs` (`FileFilter::to_sql`), `src/components/FilterBar.tsx` |
| Compare 2–4 | `src/components/Compare.tsx` |
| Migrations, snapshots | `db.rs` (`MIGRATIONS`, `Db::snapshot`) |
| Jobs, progress, cancel, background lane | `src-tauri/src/lib.rs` (`spawn_job`), `lane.rs` |
| Test fixtures | `crates/media-core/tests/common/mod.rs` |

Dropped from v0.1: Python/FastAPI, the browser-on-loopback UI, SHA-256, and the eight-project build-vs-reuse spike.

## 3. Asset identity and lifecycle

- **Canonical asset** = UUID + full BLAKE3 of the bytes. All VAS metadata attaches to the asset, never to a path.
- A `files` row (one path) points to its asset. Several paths with the same bytes share one asset.
- Assets are created **on entry to VAS** (added to a collection or selected for analysis), not for the whole library. Full hashing 500,000 files up front is unnecessary; the existing 64 KiB prehash continues to serve the physical pillar.

| Event | Result |
|---|---|
| File moved or renamed (by the user or by Organize) | Same asset; metadata intact |
| Duplicate found | One more location on the same asset |
| Drive disconnected | Asset stays; location marked offline; cached thumbnail still shown |
| File quarantined | Asset stays; location marked quarantined; restored on undo |
| Last copy purged or lost | Asset stays as **no physical file**; metadata kept and exportable |
| File rediscovered | Relinked by verified full hash |
| User removes asset from VAS | **Logical delete** — a separate, explicit, logged action; never touches files |
| Bytes changed in place | **New asset.** The old asset's metadata is offered for carry-over field by field; nothing is inherited silently |

Cleanup, optimization, recovery and undo keep working unchanged. VAS itself never moves, renames, deletes or writes into a file.

## 4. Metadata profiles

- A profile is a versioned file loaded at run time: stable field IDs, type, cardinality, controlled vocabulary, aliases, applicability, and **Korean and English display labels** (both required). Canonical values are English snake_case.
- Each field is tagged **Core** or **Extended**.
  - Core: expected on every asset the profile applies to; drives the MVP gates.
  - Extended: optional, requested and analyzed independently, added at any time.
- Character profile v1 keeps the full range from v0.1: framing, face and body orientation, camera elevation and roll, perspective, head position, gaze, eye state, expression (primary, secondary, intensity), pose, gestures/actions, outfit, hair, accessories, location, lighting, mood, and the human-assessed fields (reference role, fidelity, suitability, character ID). **Which fields are Core is decided after the accuracy proof of concept (section 9), not before.**
- A minimal landscape profile ships as the proof that a new profile needs no code change.
- Values record three states distinctly: known, unknown, not applicable; "not analyzed" is the absence of a value.
- **An asset can carry several profiles at once** (for example character and photography); each profile's values, coverage and review status are tracked separately.
- **Vocabulary order is part of the profile.** Each field lists its values in a defined order (framing from extreme close-up to wide shot; orientation around the turn), and sorting, grouping and facet lists follow that order rather than the alphabet.
- **Profiles evolve without losing history.** Field and value IDs are never reused. A renamed value keeps its ID; a retired value is marked deprecated, hidden from new entry, and still shown and searchable on assets that hold it; a split or merged value maps old to new and queues the affected assets for review. Existing values, their review state and the change log are kept under the profile version they were made with.
- Profiles are stored in tables, not hardcoded structs, so a future in-app Custom Profile Builder is a UI on existing data.

## 5. Progressive classification

| Level | Source | Status |
|---|---|---|
| 0 | Technical and extracted metadata (already in the app) | Exists |
| 1 | Basic visual classification by local AI | Architecture prepared; not in MVP |
| 2 | Profile-based AI classification and captions | MVP |
| 3 | Human-reviewed and curated | MVP |

- Assets need not reach the same level. Coverage is reported per collection and per field.
- Every value carries its source and level. A higher level is never overwritten by a lower one; human-approved values change only through explicit review.
- Analysis is requested **per field**: a batch names assets and fields, so adding an Extended field analyzes only that field.
- Batches are resumable.
- **Re-imports are told apart.** The same result for the same batch item with identical content is accepted silently as a no-op. A second result for the same item with different content is a conflict: it is held, shown beside the first, and applied only by the owner's choice.
- **Batch review.** AI proposals are reviewed in bulk: accept or reject by asset, by field across a selection, or everything that passed validation without flags, with keyboard shortcuts and a diff against current values. Flagged and conflicting items are always reviewed individually.

**Captions:** short in Korean; detailed and generation in English; each stored with its language and provenance.

## 6. AI providers

One provider interface; every provider returns the same result package into the same validator and review queue. The AI never writes to the catalogue directly.

- **Manual exchange (MVP).** The app exports a batch folder — manifest, prompt, schema, and derived previews with metadata stripped. The user takes it to ChatGPT or Claude, or runs the bundled Claude Code Skill on it, and imports the returned JSON.
- **Claude Code CLI (optional, gated).** An "Analyze selected images" button. It stays hidden until all five are verified on the owner's PC and recorded in `docs/`: authentication type, billing route, applicable terms, exactly what is transmitted, and the process permissions granted. If an API key or other paid route is detected, the app refuses to run and does not retry elsewhere.
- **Local vision model (future).** Slots into the same interface at Level 1.

**Exchange packages carry the minimum.** Asset UUID, content hash, a preview named by UUID, the requested fields and their vocabulary. No original filename, folder path, drive name, EXIF, GPS, person names, existing labels or other assets' data. Previews are re-encoded copies with all embedded metadata removed. The owner can inspect a package before it leaves the PC.

CLI safety, stated plainly: **a restricted working directory is not a sandbox, and filesystem restriction is a requirement, not a preference.** The button does not ship unless the CLI can be shown to be confined to the batch folder by an enforced mechanism (its own permission rules or an operating-system restriction), verified by a test that attempts to read a file outside it. Controls are layered — launch from Rust with an argument array and no shell; pass only copies of previews; an explicit read-only tool allowlist; no permission bypass; bounded runtime; review of the user's hooks and MCP configuration before first use; a consent dialog naming the provider and image count on every run. If confinement cannot be enforced and verified, the integration stays disabled and manual exchange remains the route.

Import rejects: unknown asset ID, hash mismatch, value outside the vocabulary, stale profile version, duplicate result, oversized payload, malformed JSON. Nothing is partially applied.

## 7. Visual discovery

Required in the MVP:

- Multi-value facets: OR within a field, AND across fields, with counts that respond to the other filters; unknown and not-analyzed selectable.
- **Group by any metadata field.**
- **Multi-level sort** (up to three keys, each ascending or descending, nulls last, stable).
- Inventory (table) view with user-chosen metadata columns.
- Batch metadata editing with a preview of changes, logged.
- Saved views (filter + sort + group + columns).
- Search across captions and metadata in Korean and English.
- Compare 2–4 assets with profile-field differences and **no keep/delete actions** in this mode.
- Classification coverage and review status per collection.
- **Viewer:** captions and profile fields shown beside the image and editable in place with controlled values, without leaving the viewer; next/previous keeps the same field focused for fast correction.

**Favorites and labels are reused, not duplicated.** The existing ♥ favorite and free-text labels remain the single implementation of favorites and tags and appear in VAS as facets and columns. They become asset-level for files that have an asset, which also fixes today's drift between copies. VAS adds only what they cannot express: typed, controlled fields.

These extend the existing Library, `FilterBar` and `Compare`; no second gallery is built.

## 8. Scope

**MVP**
- Asset record and lifecycle (section 3); profile tables and loader; character and landscape profiles.
- Manual exchange with validation, review and merge; the Claude Code Skill.
- Everything in section 7.
- Collections; metadata change log; JSON and CSV export (CSV safe against formula injection); user-facing catalogue backup.
- Reworded privacy statement in the app and docs.

**Architectural preparation (built into the design, no feature delivered)**
- Provider interface with Level 1 slot.
- Profile data model ready for a Custom Profile Builder.
- Per-subject and per-panel annotation: field addressing leaves room; no tables yet.

**Gated**
- Claude Code CLI button (section 6).

**Future**
- Local vision model and similarity search; Custom Profile Builder UI; XMP sidecars; docked inspector; English UI.

## 9. Sequence and gates

Each milestone ends with something the owner can use, not only internal plumbing.

| Phase | Work | Usable at the end | Gate |
|---|---|---|---|
| **P0 — Proof of concept (next approved activity)** | Draft character profile and prompt as files. Classify a small set of real pilot images through the manual route. No app code, no migrations. | A measured answer on which fields AI can be trusted with | Per-field agreement against the owner's own labels; Core/Extended split and vocabulary revised from the result |
| R — Regression baseline | Tests that pin down current Library behaviour (filter, sort, group, selection, compare, delete flow) before it is touched | Safer app; no visible change | Baseline green on the unmodified app |
| A — Catalogue and manual entry | Asset tables, lifecycle, profile loader; profile fields and captions viewable and editable in the Viewer | Hand-classify assets with controlled values | Section 3 lifecycle passes as tests; existing suite green; migration from a v11 database verified |
| B — Exchange | Batch export, validator, batch review, merge, Skill | AI-classify a collection and approve results in bulk | Every rejection case passes; no-op and conflict re-imports handled as specified; approved values survive re-analysis |
| C — Discovery | Facets, metadata grouping, multi-sort, table, batch edit, saved views, compare mode | Find, group and compare by metadata | Success scenario end to end on real images, across restart; regression baseline still green |
| D — Search and portability | Search index, export, backup | Search captions; take the inventory elsewhere | Korean and English retrieval incl. short terms; round trip preserves IDs, values, versions, review state |
| E — CLI (gated) | Verification record, confinement test, then the button | One-click analysis | One synthetic image, a small batch, failure cases, out-of-folder read blocked |
| F — Pilot | What If Suzy set, then a landscape folder | — | Owner finds and reuses assets; no pilot-specific code |

## 10. Verification

- **Accuracy.** P0 measures agreement field by field. The earlier "20 images, 85%" figure is a preliminary working threshold: too small a sample to be statistically conclusive, and not transferable to other profiles or models. Each profile gets its own measurement.
- **Search.** Korean and English queries, including two-syllable Korean terms and short English terms.
- **Scale.** 1,000 assets; then a synthetic 500,000-file catalogue with a realistic classified subset; then 500,000 fully classified as a stress case. Report measured timings only.
- **Regression.** The existing core test suite stays green at every phase. New tests confirm that organize, de-duplicate, quarantine, purge and undo behave as before and that asset metadata survives each.
- **Migration safety.** Automatic snapshot before migrating; migrate a copy of a real v11 database; confirm an older app refuses a newer database (existing behaviour).
- **Integrity.** Independent hash of fixture originals before and after every VAS operation.

## 11. Changes to the existing application

- Schema: appended migrations only (assets, profiles, field definitions, values, captions, collections, saved views, batches, metadata log; `files.asset_id`).
- `FileFilter` and its SQL builder: multi-value fields, metadata grouping, multi-key sort.
- Library: table mode; `FilterBar`: facets; `Compare`: non-destructive mode; Viewer: profile and caption section.
- Sidebar: a second section for VAS.
- Capabilities: save dialog. For the CLI phase only, a Rust-side process launch; the webview's network block is unchanged.
- Privacy wording in Settings, People, README and third-party notices: "nothing leaves this PC unless you choose to send selected images for AI analysis".
- Recommended alongside: narrow the asset protocol scope, currently the whole filesystem.

## 12. Trade-offs

- **Lazy asset creation** keeps hashing cost proportional to VAS use, but a file has no asset identity until it enters VAS, and rediscovery of a lost file requires a full re-hash.
- **Korean search.** SQLite's trigram index needs three or more characters, so common two-syllable Korean words would miss. Short queries fall back to a substring scan: correct, slower at scale. Measured in phase D; a custom bigram index is the fallback.
- **Facet counts at 500,000** are the main performance risk. Likely needs dedicated indexes on values and may need counts computed on demand per open facet rather than all at once.
- **Multi-level sort by metadata** joins the value table once per key; capped at three keys.
- **Bilingual captions** double caption review work.
- **A wide Extended vocabulary** costs nothing until analyzed, but each field needs its own accuracy check before it is trusted.
- **Validation in Rust against the loaded profile** instead of a JSON Schema engine: one source of truth and no new dependency; a schema file is still generated for the AI prompt.
- **Left/right orientation** is a known weak point of vision models. If P0 confirms it, orientation fields become human-entered or AI-proposed with mandatory review.

## 13. Unresolved questions

1. **P0 logistics.** Real-image classification means the owner's images go to an AI provider. Does the owner run P0 personally with the supplied prompt, or supply images to a Claude Code session with explicit consent? Results stay out of the repository either way.
2. Does the bundled SQLite include FTS5 with the trigram tokenizer? One test settles it.
3. Claude Code CLI: current flags for structured output and image input, billing route under the owner's login, and terms for invoking it from another product. The policy pages cited in v0.1 are unverified.
4. Desktop UI cannot be exercised in a cloud session (Windows-only build). UI gates need a run on the owner's PC or a Windows CI check.
5. There are no frontend tests today, and `Library.tsx` is a 1,166-line component. Phase R adds the baseline; the open point is the tool (browser-driven tests against a mocked backend are the likely choice) and how much of the delete and quarantine flow it must cover.
6. Moving labels and favorites from per-file to per-asset changes behaviour for existing users whose copies currently hold different labels. The merge rule (union is the likely default) needs the owner's decision before phase A.

## 14. Repository hygiene

This repository is public. Never committed: private images, thumbnails, generated captions, metadata inventories, the catalogue, prompts containing personal information, pilot or accuracy test datasets, logs with image paths. Fixtures are synthetic.
