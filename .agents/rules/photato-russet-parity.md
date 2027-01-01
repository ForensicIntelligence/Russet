---
trigger: always_on
description: Enforce 100% feature, UI/UX, version, docs, and microsite parity between Photato (Swift) and Russet (Rust) at every single commit.
---

# Mandatory 100% Per-Commit Feature Parity Rule (Photato <-> Russet)

**Photato** (`/Users/johnczlonka/Developer/notadobe/Photato-current`) and **Russet** (`/Users/johnczlonka/Developer/notadobe/Russet`) MUST maintain **100% feature, behavior, UX, and version alignment at EVERY commit**.

Never ship a feature, menu item, studio control, dialog option, preference toggle, onboarding page, help topic, workflow guide lesson, What's New bullet, dev diary entry, or microsite update in one app without implementing the exact equivalent in the other app in the **same commit pair**.

## Mandatory Pre-Commit Parity Gate

Before committing or pushing either repository, verify ALL 7 parity checks:

1. **Feature & Control Surface Parity (1:1):** Every node kind, menu command, toolbar control, inspector slider/field, toggle, keyboard shortcut, and edge-case fallback (such as auto-compositing non-raster layers) exists and works identically in both Photato and Russet.
2. **Core Math & Calibration Parity:** Identical Photoshop 27.2.0 pixel-calibration math, variable bindings, and execution semantics in both Swift (`PhotoCraftCore`/`PhotoCraftImaging`) and Rust (`russet-core`/`russet-imaging`/`russet-ui-core`).
3. **Unified Version & Build Number:** Both repos MUST share the exact same SemVer and Build number (`Info.plist`, `Cargo.toml`, `updates.rs`, `WhatsNew`, `.github/workflows/ci-release.yml`).
4. **Onboarding, Help, Workflow Guide & What's New Parity:** Both apps document every new feature in Onboarding Welcome Tour, Help Center, Workflow Guide, and What's New (`Latest Build` + `Previous Build`).
5. **Dev Diaries, READMEs & GitHub Pages Microsites Parity:** Both `DEVELOPER_DIARY.md` / `DEV_DIARY.md`, `README.md`, and `docs/index.html` (`forensicintelligence.github.io/Photato/` and `forensicintelligence.github.io/Russet/`) reflect the same release and feature set.
6. **Automated Test & Lint Verification in BOTH Repos:**
   - Photato: `swift test` green on affected suites.
   - Russet: `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` green.
7. **Paired Commit & Release Reporting:** Always commit and push the matching commit pair together (updating `SYNC_STATE.json` when applicable) and report both commit SHAs in the response.
