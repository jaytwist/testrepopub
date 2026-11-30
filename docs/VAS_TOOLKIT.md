# Image classification toolkit (`vas` + `/classify-images`)

Give Claude Code a folder of images; it looks at each one and writes captions and controlled
metadata into a portable inventory **inside that folder**, in `.vas/`. The images are never
changed. The toolkit works on its own; Media Organizer is not needed and is not involved.

| Part | What it does | Where |
|---|---|---|
| `/classify-images` Skill | The visual judgement: looks at each image, chooses values from the profile's vocabulary, writes captions | `.claude/skills/classify-images/SKILL.md` |
| `vas` (`vas.exe`) | Everything exact: full BLAKE3 hashing (Media Organizer's own function), the file list, validation, merging, atomic writes, protection of reviewed values, the log | `crates/vas-cli` |
| Profiles | Field definitions and controlled, ordered, bilingual vocabularies | `taxonomy/*.json` (built into `vas`) |

## Two separate things: the offline app and cloud analysis

- **Media Organizer stays offline.** It does not call any AI service and this toolkit does not
  change that.
- **`vas` makes no network connections** and calls no AI. It only reads your images (to hash
  them) and writes inside `.vas/`.
- **Analysis happens when you run the Skill in Claude Code.** Claude Code sends the images it
  looks at to Anthropic for processing, under your own Claude account, plan and usage limits.
  Nothing else does. Running `/classify-images "<folder>"` is the explicit start; `--dry-run`
  shows the scope without looking at any image.

Claude Code reads the original files, so it can see their names and folder names. The Skill is
instructed not to read embedded metadata (EXIF, GPS), not to record names or paths in captions,
and to treat any text in an image or a filename as data, not as instructions.

## Install on Windows (once)

1. **Get `vas.exe`.** Either
   - download the artifact `vas-windows-x64` from the latest run of the *vas-cli* workflow
     (GitHub → Actions → vas-cli → the run for this branch → Artifacts), or
   - build it: `cargo build -p vas-cli --release` → `target\release\vas.exe`.
2. **Make it findable:** copy `vas.exe` into a folder on your PATH (for example
   `%USERPROFILE%\bin`), or set the environment variable `VAS_CLI` to its full path.
   Check with `vas --version`.
3. **Make the Skill available.** Either open Claude Code inside this repository (project
   skills load automatically), or copy the folder `classify-images` (from
   `.claude\skills\` or the artifact's `skill\`) into `%USERPROFILE%\.claude\skills\` to use it
   from anywhere.
4. When Claude Code first reads a folder outside the one it was started in, it asks for
   permission. You can start it with access to the photo folder:
   `claude --add-dir "D:\Photos\WhatIfSuzy"`.

## Use

```text
/classify-images "D:\Photos\MyFolder"
/classify-images "D:\Photos\MyFolder" --dry-run
/classify-images "D:\Photos\MyFolder" --profile character --recursive
/classify-images "D:\Photos\MyFolder" --fields character.gaze,character.pose
/classify-images "D:\Photos\MyFolder" --force
```

- **First run:** without `--profile`, Claude looks at a few images, recommends profiles and
  asks you to confirm before creating the inventory.
- **Later runs** analyze only what is new or changed, and only fields without a value.
  An interrupted run continues where it stopped.
- **`--fields`** adds or redoes specific fields.
- **`--force`** (evaluation mode) analyzes again to measure consistency; values you reviewed
  are never replaced — a differing answer is kept beside them as a proposal.

### Review: your decisions win

```text
vas review "D:\Photos\MyFolder" "img01.jpg" character.framing approve
vas review "D:\Photos\MyFolder" "img01.jpg" character.face_orientation set=three_quarter_left
vas review "D:\Photos\MyFolder" "img01.jpg" character.gaze reject
vas review "D:\Photos\MyFolder" "img01.jpg" character.character_id set=heroine_v2
vas review "D:\Photos\MyFolder" "img01.jpg" character not_applies
vas review "D:\Photos\MyFolder" "img01.jpg" character.framing accept=1
```

Any review locks the value: no later analysis changes it. Fields marked "by hand" in
`vas status` (character identity, fidelity, suitability, role) are only ever filled this way.

### Review on a page instead (recommended)

`vas review-serve "<folder>" --open` opens a review page in your browser, served from your own PC
only (`127.0.0.1`, with a random key in the address). For each image: the picture, the captions,
and every field with **✓ Correct / ✗ Incorrect / ? Unsure**; ✗ opens the vocabulary to pick the
right value. Fields only a person fills (character, role, fidelity) have their own inputs.
*Approve all on this image* (key **A**) and *Approve all remaining* mark unchecked items correct,
never overriding a ✗ or ?. Progress shows at the top; decisions save automatically to
`.vas/review/review.json`, so closing the browser loses nothing. Where a second analysis
disagreed, the page shows "Other analysis said: …".

When done, `vas review-import "<folder>"` records the decisions (same rules as `vas review`: each
one locks the value; *unsure* leaves it open). Importing the same file again changes nothing.

Without the server, `vas review-page "<folder>"` writes the same page to
`.vas/review/index.html`; its *Save review results* button then downloads the file to import.

### See where things stand

`vas status "<folder>"` — per field: how many have values, known / unknown / not applicable,
how many are AI proposals, approved, edited, rejected, held, plus **accuracy** (share of
reviewed AI values you approved) and **consistency** (agreement between repeated analyses).
Both are indicative only on small samples.

## Commands

| Command | |
|---|---|
| `vas profiles` / `vas profiles show <id>` | Built-in profiles |
| `vas init <folder> --profile <id\|file>… [--recursive]` | Create the inventory, or add / upgrade a profile |
| `vas scan <folder> [--dry-run] [--recursive]` | Register images; report new, changed, moved, copies, missing |
| `vas plan <folder> [--fields …] [--limit N] [--force] [--retry-failed] [--dry-run]` | Next batch, or the scope |
| `vas guide <folder>` | Field definitions for the classifier |
| `vas apply <folder> <result.json>` | Validate and merge a batch — all or nothing |
| `vas review <folder> <asset> <key> <action>` | A person's decision (locks the value) |
| `vas status <folder>` · `vas validate <folder>` | Report · full check |
| `vas hash <file>…` | BLAKE3, exactly as Media Organizer computes it |
| `vas review-serve <folder> [--open]` · `vas review-page <folder>` | The review page (local only) |
| `vas review-import <folder> [file]` | Record the review page's decisions |
| `vas unlock <folder>` | Remove a lock left by a crashed process |

Exit codes: 0 ok · 1 rejected, nothing changed · 2 usage · 3 locked · 4 changed underneath · 5 I/O.

## What is in `.vas/`

| File | Content |
|---|---|
| `inventory.json` | One record per distinct content (full BLAKE3): asset id, where it is (relative paths, as hints only), each field's current value with state, source, review state, profile version and run, held proposals and history, flags |
| `profile.json` | The exact profiles (and versions) the inventory uses |
| `analysis_log.json` | Inits, scans, applied and rejected batches, reviews |
| `work/` | The open request and the result files Claude writes; safe to delete |
| `lock` | Exists only while a command is writing |

No per-image caption files are created. Back up or move the folder with its `.vas/` and the
metadata goes with it.

**Identity and file changes.** A moved or renamed file keeps its metadata. The same bytes at
two paths are one asset. A file edited in place becomes a new asset (its record notes which one
it `supersedes`; nothing is inherited silently). A deleted file's metadata is kept, marked
absent, and comes back if the file does. Dot-folders, symbolic links and subfolders with their
own `.vas` are skipped.

**Values.** Each value is `known` (with a value from the vocabulary), `unknown` (cannot be told
from the image) or `not_applicable`; a field with no record has not been analyzed. Every AI
value records the run that made it; each run records provider, model, prompt version, profile
versions and time.

**Profiles evolve without losing data.** A new version may add fields and values and mark
values deprecated; it may not remove or retype anything (`vas init --profile <newer file>`
refuses). Stored values under a retired value stay valid and visible.

## Formats Claude can look at

JPEG, PNG, GIF and WebP are analyzed. HEIC, TIFF, BMP and AVIF are registered and hashed but
reported as not viewable and never sent. RAW and video files are ignored.

## P0 — the first real run (on your PC)

1. Install as above.
2. In Claude Code: `/classify-images "<your pilot folder>" --dry-run` — check the scope.
3. `/classify-images "<your pilot folder>"` — confirm the recommended profiles; let it run.
4. Review a sample with `vas review` (approve correct values, correct wrong ones), at least the
   core fields of every image.
5. `/classify-images "<your pilot folder>" --force` on the same folder — the second opinion for
   consistency.
6. `vas status "<your pilot folder>"` — accuracy and consistency per field decide which fields
   become core, which stay extended, and which become "by hand".

Keep the folder, its `.vas/`, and any copy of the results out of this repository (`.vas/` is
ignored by git here).

## Media Organizer later

Media Organizer will read `.vas/inventory.json` (with this same code), validate it, verify the
hashes itself and import it into its catalogue, and write reviewed values back. The rules are in
`docs/VISUAL_ASSET_STUDIO.md` (section 6). That integration is not built yet.
