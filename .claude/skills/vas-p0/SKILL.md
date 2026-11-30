---
name: vas-p0
description: Run the complete P0 test of the image classification toolkit on a local image folder, end to end, for a non-technical user — safe test copy, original hashes, dry run, classification, validation, a visual review page, recording the user's decisions, a second pass for consistency, integrity check, incremental / rename / recovery tests, and a final report. Use when the user gives an image folder and asks to run P0, test the classification, or "handle everything".
argument-hint: "\"<image folder>\""
---

# P0 — automated test run

Arguments: `$ARGUMENTS` (the image folder).

The user's experience must be: **give a folder → you do everything → they review on a page.**
Never ask the user to type a command. Run every command yourself. Ask the user only for:
(1) permission to install something, (2) confirming the profile choice, (3) reviewing on the page
and saying when they are done. If something blocks you, name the exact blocker and the single
smallest thing the user must do.

Keep a running log of what you did and what happened; it goes into the report (step 14).

## Ground rules

- **Never change, move, rename or delete anything in the original folder.** Every test that
  changes files (renames, copies, deletions) happens only in the test copy.
- Write only into the test copy and its `.vas\` folder.
- Images are viewed by Claude through this Claude Code session (processed by Anthropic under the
  user's own account and limits). Say this once, before the first image is viewed.
- Follow the `classify-images` skill's hard rules and classification guidance for step 6.

## 1. Find the tool

Look for `vas.exe`, in this order, and use its full path (call it `VAS` below) everywhere:
1. the current folder and its parent;
2. `vas` on PATH; the `VAS_CLI` environment variable;
3. `%USERPROFILE%\Downloads\MediaOrganizer-portable\vas\vas.exe`, and any
   `MediaOrganizer-portable\vas\vas.exe` under `%USERPROFILE%\Downloads` or `%USERPROFILE%\Desktop`.

Run `VAS --version` and `VAS profiles`. If not found: stop and tell the user "Download
MediaOrganizer-portable.zip again and unzip it into Downloads", nothing more.

## 2. The classification skill

If `classify-images` is already available in this session (it is when Claude Code was started in
the toolkit's `vas` folder), do nothing. Otherwise ask once: "May I install the classification
skill for your user account? (copies one file into %USERPROFILE%\.claude\skills)". On yes, copy
the `classify-images` folder from next to `vas.exe` (`.claude\skills\classify-images`) to
`%USERPROFILE%\.claude\skills\`. If the user declines, follow
`<vas folder>\.claude\skills\classify-images\SKILL.md` by reading it directly.

## 3. Safe test copy

- Source = the given folder. Count its images (jpg, jpeg, png, gif, webp, heic, tif, tiff, bmp,
  avif), including subfolders, skipping dot-folders.
- Test copy = a sibling folder named `<source folder name>-VAS-P0` (for
  `C:\Users\Jay\WhatifSuzy\data` that is `C:\Users\Jay\WhatifSuzy\data-VAS-P0`). If it exists and
  already has `.vas\`, ask whether to continue that run or start fresh (fresh = a new folder with
  `-2`, never deleting the old one).
- Copy only image files, keeping subfolders and timestamps, for example
  `robocopy "<source>" "<copy>" *.jpg *.jpeg *.png *.gif *.webp *.heic *.heif *.tif *.tiff *.bmp *.avif /E /COPY:DAT /DCOPY:T /XD .vas`
  (robocopy exit codes below 8 mean success).
- Create `<copy>\.vas\p0\` for everything this test writes.

## 4. Record original hashes

`VAS hash` every image in the source and every image in the copy (full paths). Save as
`<copy>\.vas\p0\source-before.txt` and `copy-before.txt`. Confirm the copy's hashes match the
source's file by file.

## 5. Dry run

`VAS scan "<copy>" --dry-run --recursive`. Report the counts in one line (images, viewable,
not viewable).

## 6. Classify

1. View up to 4 images spread across the copy, recommend profiles (core is always included;
   `character` if people or human-like characters are a main subject; `landscape` if outdoor
   scenes are), and ask the user to confirm in one short question.
2. `VAS init "<copy>" --profile …  --recursive`, then `VAS scan "<copy>" --json`.
3. Classify everything with the `classify-images` procedure (guide → plan → view → result file →
   apply, batch by batch). Note per batch: time, images, failures, rejected-and-corrected applies.

## 7. Validate

`VAS validate "<copy>"` must say valid. `VAS status "<copy>" --json` → save to
`<copy>\.vas\p0\status-after-pass1.json`.

## 8–10. Visual review

1. Start the review page in the background: `VAS review-serve "<copy>" --open`. It opens the
   browser on a page served from this PC only. Keep it running until step 10 is done.
2. Tell the user, in a few lines:
   - the page shows each image with its captions and fields;
   - mark each item **✓ Correct**, **✗ Incorrect** (then pick the right value) or **? Unsure**;
   - the items under "Check these" matter most; "More fields" is optional;
   - fill "Your input" (for example who the character is) — the AI never guesses identity;
   - **A** or *Approve all on this image* marks the rest correct; everything saves by itself;
   - say "done" here when finished.
   If the browser did not open, give them the address the command printed.
3. When the user says done: `VAS review-import "<copy>"` and report the counts. Stop the server.

## 11. Second pass

Classify again with `--force` (evaluation mode): reviewed values are never replaced; differing
answers are kept beside them. Then `VAS status "<copy>" --json` →
`<copy>\.vas\p0\status-after-pass2.json`.

## 12. Integrity

Hash the source and the copy again (`source-after.txt`, `copy-after.txt`). Both must equal their
"before" files exactly. Also confirm the source folder contains no `.vas` and no new files.

## 13. Incremental, rename and recovery tests (on the copy only)

Record each as passed or failed, with what was observed:
1. **Nothing to redo:** `VAS scan` then `VAS plan "<copy>" --dry-run` → no assets to analyze.
2. **Rename:** rename one image (add `-renamed` before the extension); `VAS scan` → reports
   moved 1; that asset still has its captions and reviewed values (check in `inventory.json` by
   its asset id). Rename it back; scan again.
3. **Duplicate:** copy one image to `<name>-dup.<ext>`; scan → one extra location on the same
   asset, no new asset. Delete the duplicate; scan.
4. **Missing and recovered:** move one image into `<copy>\.vas\p0\parked\`; scan → missing 1,
   asset kept as absent with its metadata. Move it back; scan → back again 1, same asset id.
5. **Interrupted batch:** `VAS plan "<copy>" --force --limit 2 --json`, do not apply it; plan
   again → the same work is offered; nothing changed (`VAS validate`).
6. **Stale lock:** create `<copy>\.vas\lock`; `VAS scan` → refused as locked; `VAS unlock`; scan
   works.
7. **Bad result refused:** write a result file for the plan in test 5 with one invalid value;
   `VAS apply` → rejected, inventory revision unchanged.
After the tests, re-hash the copy: identical to `copy-before.txt`.

## 14. Report

Write `<copy>\.vas\p0\P0-report.html` — a single self-contained page (no external files or
scripts), readable in Korean and English headings — and open it. Contents:
1. **Summary:** pass / fail per goal — workflow ran, originals unchanged, accuracy per field,
   consistency per field.
2. **Environment:** Windows version, vas version, Claude Code version, model id, date, duration.
3. **Data:** images found / viewable / not viewable / failed; profiles and versions.
4. **Accuracy and consistency per field** (table from `status-after-pass2.json`): reviewed,
   approved, corrected, rejected, unsure, accuracy, consistency, with n. Mark fields under 85%
   accuracy or 80% consistency, and say these are indicative at this sample size.
5. **Captions:** how many Korean short captions were corrected; a short note on quality.
6. **Tests:** each test in steps 12–13 with result and evidence.
7. **Problems and observations:** rejected applies and why, failures, anything slow or confusing.
8. **Recommendation:** for each field — keep automatic, AI-with-mandatory-review, or by hand —
   and vocabulary changes suggested by the corrections.

Do not put image content beyond the captions, file paths outside the test copy, or personal
details in the report. Finally tell the user where the report and the test copy are, and that the
original folder was not changed. Leave the test copy in place.
