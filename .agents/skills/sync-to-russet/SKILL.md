---
name: sync-to-russet
description: >-
  Port approved commits from Photato (Swift) `main` to Russet (Rust) `main`,
  preserving Photoshop 27.2.0 pixel-calibrated math, running cargo clippy and
  cargo test --workspace, updating SYNC_STATE.json, and committing & pushing to
  Russet `main`.
---

# Photato (Swift) → Russet (Rust) Commit-Sync Pipeline

Use this runbook whenever new approved commits appear on **Photato `main`** (`/Users/johnczlonka/Developer/notadobe/Photato-current`) and must be ported idiomatically to **Russet `main`** (`/Users/johnczlonka/Developer/notadobe/Russet`).

## Source & Target Repositories

- **Source (Swift primary):** `/Users/johnczlonka/Developer/notadobe/Photato-current` (branch `main`)
- **Target (Rust mirror):** `/Users/johnczlonka/Developer/notadobe/Russet` (branch `main`)
- **Sync Ledger:** `/Users/johnczlonka/Developer/notadobe/Russet/SYNC_STATE.json`
- **Sync CLI:** `/Users/johnczlonka/Developer/notadobe/Russet/scripts/russet_sync.py`

## Procedure (Execute Strictly in Order)

### 1. Check Pending Photato `main` Commits
Run:
```bash
python3 /Users/johnczlonka/Developer/notadobe/Russet/scripts/russet_sync.py status
```
- If the output begins with `UP_TO_DATE`, stop immediately and report that Russet is already synced with Photato `main`.
- Ensure Russet working tree is clean on `main` (`git -C /Users/johnczlonka/Developer/notadobe/Russet status --short` and `git -C /Users/johnczlonka/Developer/notadobe/Russet branch --show-current`).

### 2. Inspect Each Pending Commit in Chronological Order
For each pending `<sha>` returned by `status` (oldest first):
```bash
python3 /Users/johnczlonka/Developer/notadobe/Russet/scripts/russet_sync.py inspect <sha>
```
Review the Swift diff carefully. If a diff was truncated, read the full changed Swift files directly in `/Users/johnczlonka/Developer/notadobe/Photato-current`.

### 3. Port Idiomatically to Rust
Map each changed Swift area to its target Rust crate in `/Users/johnczlonka/Developer/notadobe/Russet`:
- `PhotoCraftCore/` → `crates/russet-core/` (document model, surfaces, tiled backing, layers, masks, history, actions, selections, color/blend math)
- `PhotoCraftImaging/MetalComputeEngine.swift` → `crates/russet-gpu/` (`src/shaders.wgsl` universal Metal/Vulkan/DX12/OpenGL WGSL compute shaders + `src/lib.rs` compute pipelines, 2D workgroup dispatch, and optional vendor-native CUDA/ROCm/Intel Level Zero/OpenCL hooks)
- `PhotoCraftImaging/` → `crates/russet-imaging/` (Photoshop 27.2.0-calibrated CPU kernels, filters, adjustments, codecs)
- `PhotoCraft/Automation*`, `Adobe*`, `OpenRouter*`, `web-studio/` → `crates/russet-api/`
- `PhotoCraft/` (UI, tools, menus, dialogs, Workflow Guide) → `crates/russet-app/`
- `Tests/` → corresponding Rust `#[cfg(test)]` unit tests in the matching crate

Porting standards:
1. **Preserve exact Photoshop 27.2.0 mathematical calibration** — integer rounding rules, color-space matrices (ACE `XYZ_D50`, sRGB, Lab), blend formulas, boundary clamping, and edge cases must match the Swift implementation bit-for-bit where applicable.
2. **Write idiomatic, safe Rust** — zero `unwrap()` on untrusted input, clean error types, zero clippy warnings.
3. **Add/update Rust unit tests** covering every newly ported behavior, bug fix, or filter kernel. Every GPU shader ported to `crates/russet-gpu/src/shaders.wgsl` MUST include a GPU-vs-CPU parity unit test (`ComputeEngine::auto_detect()` vs `CpuBackend`) verifying bit-exact (`MAXERR == 0`) or calibrated accuracy, and must keep `--no-default-features` CPU fallback compiling cleanly for headless CI.
4. **Skip non-code commits cleanly** — if a Photato commit only touches macOS release zips (`downloads/`), showcase videos, or `.agents/` metadata with zero portable code changes, do NOT fabricate empty Rust changes; instead mark it `--status skipped` with a clear note in `SYNC_STATE.json`.

### 4. Verify Before Committing (Hard Gate)
Run:
```bash
python3 /Users/johnczlonka/Developer/notadobe/Russet/scripts/russet_sync.py verify
```
This runs:
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`

**NEVER commit or push if either clippy or tests fail.** Fix all warnings and test failures first. If genuinely blocked by a missing cross-platform dependency or upstream ambiguity, stop without committing broken code and report the exact blocker clearly.

### 5. Update Ledger, Commit & Push to Russet `main`
Once `verify` passes cleanly:
1. Record the commit in `SYNC_STATE.json`:
   ```bash
   python3 /Users/johnczlonka/Developer/notadobe/Russet/scripts/russet_sync.py record <sha> --status ported --notes "<concise 1-line summary>"
   ```
   *(Use `--status skipped` if the Photato commit had no portable source changes.)*
2. Stage all changes in `/Users/johnczlonka/Developer/notadobe/Russet` and commit to `main` with a clear subject and trailer:
   ```bash
   git -C /Users/johnczlonka/Developer/notadobe/Russet add -A
   git -C /Users/johnczlonka/Developer/notadobe/Russet commit -m "Port Photato@<short_sha>: <concise summary>" -m "Ported-From: ForensicIntelligence/Photato@<full_sha>"
   ```
3. Push to `origin main`:
   ```bash
   git -C /Users/johnczlonka/Developer/notadobe/Russet push origin main
   ```
4. Repeat for the next pending commit until `status` prints `UP_TO_DATE`.
