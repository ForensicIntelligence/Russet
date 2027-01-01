---
trigger: always_on
description: Require a short, non-UHD before-and-after video uploaded to GitHub whenever pushing a build with visibly obvious fixes.
---

# Before-and-After Video on Build Pushes

Whenever pushing a new build or release to GitHub (`ForensicIntelligence/Russet` or `ForensicIntelligence/Photato`):

1. **Visibility gate (skip non-visual changes)**:
   - Only create and upload a video when the build contains **visibly obvious** UI, UX, interaction, or rendering fixes.
   - Skip for pure backend, refactor, CI, dependency, or non-visual changes.

2. **Capture BEFORE before overwriting the build**:
   - Before replacing the previous local `.app` / binary, capture a short **BEFORE** screen recording demonstrating the bug(s) on the prior build.
   - After building and verifying the new build, capture the matching **AFTER** recording demonstrating the fix(es).

3. **Keep it short and lightweight (not UHD)**:
   - Target **720p (`1280x720`) at `30 fps`**, H.264 (`yuv420p`, `-movflags +faststart`), CRF ~24 (compact file size, typically a few MB).
   - Keep runtime **short** (roughly 15 to 45 seconds total; tight cuts, zero dead air).
   - Label `BEFORE` and `AFTER` clearly (sequential or split-screen) with brief callouts naming each fix.

4. **Upload to GitHub (keep Git history clean)**:
   - Upload the `.mp4` to the GitHub Release via `gh release upload <tag> <before-after.mp4> --clobber` (or attach/link it on the PR or release notes), rather than committing large binary `.mp4` files into the Git object store.
   - Report the GitHub link to the uploaded video in the final response.
