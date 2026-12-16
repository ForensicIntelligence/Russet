#!/usr/bin/env python3
"""Photato (Swift) -> Russet (Rust) Commit-Sync Pipeline CLI.

Commands:
  status   Show pending commits on Photato `main` since `last_synced_sha`.
  inspect  Show a structured porting dossier (files, crate mapping, filtered diff) for a commit SHA.
  enqueue  Record a newly committed Photato `main` SHA into `.russet-sync/pending.jsonl` (called by git hooks).
  verify   Run `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`.
  record   Update `SYNC_STATE.json` after porting/skipping a Photato commit and clear it from the queue.
"""

import argparse
import datetime
import json
import subprocess
import sys
from pathlib import Path

RUSSET_ROOT = Path(__file__).resolve().parent.parent
STATE_PATH = RUSSET_ROOT / "SYNC_STATE.json"
QUEUE_DIR = RUSSET_ROOT / ".russet-sync"
QUEUE_PATH = QUEUE_DIR / "pending.jsonl"


def load_state():
    return json.loads(STATE_PATH.read_text(encoding="utf-8"))


def save_state(state):
    STATE_PATH.write_text(json.dumps(state, indent=2) + "\n", encoding="utf-8")


def git(repo, *args, check=True):
    res = subprocess.run(
        ["git", "-C", str(repo), *args],
        capture_output=True,
        text=True,
        check=check,
    )
    return res.stdout.strip()


def map_file_to_crate(path, state):
    for pref in state.get("skip_prefixes", []):
        if path.startswith(pref):
            return "skip"
    lower = path.lower()
    for ext in state.get("skip_extensions", []):
        if lower.endswith(ext):
            return "skip"
    for entry in state.get("module_map", []):
        if path.startswith(entry["swift_prefix"]):
            return entry["rust_crate"]
    return "unmapped"


def pending_commits(state):
    src = Path(state["source_repo"])
    branch = state.get("source_branch", "main")
    base = state["last_synced_sha"]

    # Also check if origin/<branch> has fetched commits ahead of local <branch>, without mutating Photato
    head_ref = branch
    try:
        shas_raw = git(src, "rev-list", "--reverse", "--first-parent", f"{base}..{head_ref}")
    except subprocess.CalledProcessError:
        shas_raw = ""

    shas = [s.strip() for s in shas_raw.splitlines() if s.strip()]
    already = {h["photato_sha"] for h in state.get("history", [])}
    out = []
    for sha in shas:
        if sha in already:
            continue
        subj = git(src, "show", "-s", "--format=%s", sha)
        date = git(src, "show", "-s", "--format=%cI", sha)
        files_raw = git(src, "diff-tree", "--no-commit-id", "--name-only", "-r", "-m", "--first-parent", sha)
        files = [f for f in files_raw.splitlines() if f.strip()]
        portable = [f for f in files if map_file_to_crate(f, state) != "skip"]
        crates = sorted({map_file_to_crate(f, state) for f in portable})
        out.append({
            "sha": sha,
            "short_sha": sha[:7],
            "subject": subj,
            "committed_at": date,
            "total_files": len(files),
            "portable_files": len(portable),
            "target_crates": crates,
        })
    return out


def cmd_status(args):
    state = load_state()
    src = Path(state["source_repo"])
    branch = state.get("source_branch", "main")
    head_sha = git(src, "rev-parse", branch)
    pending = pending_commits(state)

    if args.json:
        print(json.dumps({
            "status": "UP_TO_DATE" if not pending else "PENDING",
            "source_branch": branch,
            "source_head": head_sha,
            "last_synced_sha": state["last_synced_sha"],
            "pending_count": len(pending),
            "pending": pending,
        }, indent=2))
        return 0

    if not pending:
        print(f"UP_TO_DATE: Russet is synced with Photato {branch} @ {head_sha[:7]}.")
        return 0

    print(f"PENDING: {len(pending)} commit(s) on Photato `{branch}` awaiting Rust port to Russet:")
    for item in pending:
        crates = ", ".join(item["target_crates"]) if item["target_crates"] else "docs/artifacts only"
        print(f"  - {item['short_sha']}  {item['subject']}")
        print(f"      files: {item['portable_files']}/{item['total_files']} portable  |  crates: {crates}")
    return 0


def cmd_inspect(args):
    state = load_state()
    src = Path(state["source_repo"])
    sha = git(src, "rev-parse", args.sha)
    meta = git(src, "show", "-s", "--format=%H%n%an <%ae>%n%cI%n%B", sha)
    files_raw = git(src, "diff-tree", "--no-commit-id", "--name-status", "-r", "-m", "--first-parent", sha)

    by_crate = {}
    portable_paths = []
    skipped_paths = []
    for line in files_raw.splitlines():
        if not line.strip():
            continue
        parts = line.split("\t")
        status_code = parts[0]
        path = parts[-1]
        crate = map_file_to_crate(path, state)
        if crate == "skip":
            skipped_paths.append(f"{status_code}\t{path}")
        else:
            portable_paths.append(path)
            by_crate.setdefault(crate, []).append(f"{status_code}\t{path}")

    print("=== PHOTATO COMMIT PORTING DOSSIER ===")
    print(meta)
    print("\n=== TARGET RUST CRATE MAPPING ===")
    if by_crate:
        for crate, items in sorted(by_crate.items()):
            print(f"\n[{crate}]")
            for it in items:
                print(f"  {it}")
    else:
        print("  (No portable source files — eligible to record as `skipped`.)")

    if skipped_paths:
        print(f"\n=== SKIPPED NON-PORTABLE / ARTIFACT FILES ({len(skipped_paths)}) ===")
        for sp in skipped_paths[:20]:
            print(f"  {sp}")
        if len(skipped_paths) > 20:
            print(f"  ... and {len(skipped_paths) - 20} more")

    if portable_paths and not args.no_diff:
        print("\n=== FILTERED SOURCE DIFF ===")
        diff_args = ["show", "--first-parent", "--format=", sha, "--", *portable_paths]
        diff = git(src, *diff_args)
        max_chars = args.max_diff_chars
        if len(diff) > max_chars:
            print(diff[:max_chars])
            print(f"\n... [diff truncated at {max_chars} chars; inspect individual files directly in {src}] ...")
        else:
            print(diff)
    return 0


def cmd_enqueue(args):
    state = load_state()
    src = Path(state["source_repo"])
    branch = state.get("source_branch", "main")
    sha = git(src, "rev-parse", args.sha)
    already = {h["photato_sha"] for h in state.get("history", [])}
    if sha in already:
        return 0
    subj = git(src, "show", "-s", "--format=%s", sha)
    QUEUE_DIR.mkdir(parents=True, exist_ok=True)
    existing = set()
    if QUEUE_PATH.exists():
        for line in QUEUE_PATH.read_text(encoding="utf-8").splitlines():
            try:
                existing.add(json.loads(line)["sha"])
            except Exception:
                pass
    if sha not in existing:
        entry = {
            "sha": sha,
            "branch": branch,
            "subject": subj,
            "enqueued_at": datetime.datetime.now().astimezone().isoformat(timespec="seconds"),
        }
        with QUEUE_PATH.open("a", encoding="utf-8") as fh:
            fh.write(json.dumps(entry) + "\n")
    return 0


def cmd_verify(args):
    print("Running cargo clippy --workspace --all-targets -- -D warnings ...", flush=True)
    r1 = subprocess.run(
        ["cargo", "clippy", "--workspace", "--all-targets", "--", "-D", "warnings"],
        cwd=str(RUSSET_ROOT),
    )
    if r1.returncode != 0:
        print("VERIFY FAILED: cargo clippy reported errors.", file=sys.stderr)
        return r1.returncode

    print("Running cargo test --workspace ...", flush=True)
    r2 = subprocess.run(["cargo", "test", "--workspace"], cwd=str(RUSSET_ROOT))
    if r2.returncode != 0:
        print("VERIFY FAILED: cargo test reported failures.", file=sys.stderr)
        return r2.returncode

    print("VERIFY PASSED: cargo clippy + cargo test --workspace are 100% green!")
    return 0


def cmd_record(args):
    state = load_state()
    src = Path(state["source_repo"])
    sha = git(src, "rev-parse", args.sha)
    subj = git(src, "show", "-s", "--format=%s", sha)
    now = datetime.datetime.now().astimezone().isoformat(timespec="seconds")

    russet_sha = args.russet_sha
    if not russet_sha:
        try:
            russet_sha = git(RUSSET_ROOT, "rev-parse", "--short", "HEAD")
        except Exception:
            russet_sha = None

    state["last_synced_sha"] = sha
    state["last_synced_subject"] = subj
    state["history"] = [h for h in state.get("history", []) if h["photato_sha"] != sha]
    state["history"].append({
        "photato_sha": sha,
        "photato_subject": subj,
        "russet_sha": russet_sha,
        "status": args.status,
        "synced_at": now,
        "notes": args.notes or "",
    })
    save_state(state)

    # Remove from local pending queue if present
    if QUEUE_PATH.exists():
        kept = []
        for line in QUEUE_PATH.read_text(encoding="utf-8").splitlines():
            try:
                if json.loads(line).get("sha") != sha:
                    kept.append(line)
            except Exception:
                pass
        if kept:
            QUEUE_PATH.write_text("\n".join(kept) + "\n", encoding="utf-8")
        else:
            QUEUE_PATH.unlink(missing_ok=True)

    print(f"Recorded Photato {sha[:7]} ({args.status}) in SYNC_STATE.json.")
    return 0


def main():
    p = argparse.ArgumentParser(description="Photato -> Russet Swift-to-Rust commit sync helper")
    sub = p.add_subparsers(dest="cmd", required=True)

    ps = sub.add_parser("status", help="Show unported Photato main commits")
    ps.add_argument("--json", action="store_true", help="Output machine-readable JSON")
    ps.set_defaults(func=cmd_status)

    pi = sub.add_parser("inspect", help="Inspect commit diff & Rust crate mapping")
    pi.add_argument("sha", help="Photato commit SHA (or ref)")
    pi.add_argument("--no-diff", action="store_true", help="Omit unified diff")
    pi.add_argument("--max-diff-chars", type=int, default=60000, help="Truncate diff above this many chars")
    pi.set_defaults(func=cmd_inspect)

    pe = sub.add_parser("enqueue", help="Enqueue a newly committed Photato main SHA")
    pe.add_argument("sha", default="HEAD", nargs="?")
    pe.set_defaults(func=cmd_enqueue)

    pv = sub.add_parser("verify", help="Run clippy + workspace tests in Russet")
    pv.set_defaults(func=cmd_verify)

    pr = sub.add_parser("record", help="Record a synced/skipped Photato commit in SYNC_STATE.json")
    pr.add_argument("sha", help="Photato commit SHA")
    pr.add_argument("--status", choices=["ported", "skipped", "partial"], default="ported")
    pr.add_argument("--russet-sha", default="", help="Optional Russet commit SHA")
    pr.add_argument("--notes", default="", help="Short porting summary")
    pr.set_defaults(func=cmd_record)

    args = p.parse_args()
    sys.exit(args.func(args))


if __name__ == "__main__":
    main()
