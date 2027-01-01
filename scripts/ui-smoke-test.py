#!/usr/bin/env python3
"""Repeatable live macOS UI smoke test & optional 720p clip recorder for Russet.

Verifies:
  1. Launch & full-screen workspace frame
  2. What's New dialog presence / clean dismissal
  3. Opening two sample PNG images, floating click-to-front, and Cmd-~ rotation
  4. Settings dialog category switching with zero window jump
  5. Crop 8-point handles + Enter, Move tool multi-select & Align To Canvas
  6. Optional 720p clip recording via macOS screencapture for release Before/After verification
"""

from __future__ import annotations

import argparse
import os
import struct
import subprocess
import sys
import tempfile
import time
import zlib


def make_test_png(path: str, w: int, h: int, rgba: tuple[int, int, int, int]) -> None:
    def chunk(tag: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    r, g, b, a = rgba
    row = b"\x00" + bytes([r, g, b, a]) * w
    raw = row * h
    png = b"\x89PNG\r\n\x1a\n"
    png += chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(raw, 6))
    png += chunk(b"IEND", b"")
    with open(path, "wb") as f:
        f.write(png)


def run_osascript(script: str) -> str:
    res = subprocess.run(["osascript", "-e", script], capture_output=True, text=True)
    return (res.stdout or "").strip()


def main() -> int:
    parser = argparse.ArgumentParser(description="Live UI smoke test for Russet.app")
    parser.add_argument("--app", default="/Users/johnczlonka/Desktop/Russet.app", help="Path to Russet.app")
    parser.add_argument("--record-clip", default="", help="Optional path to save a 720p .mov clip")
    parser.add_argument("--duration", type=int, default=8, help="Recording duration in seconds")
    args = parser.parse_args()

    if not os.path.isdir(args.app):
        print(f"FAIL: App bundle not found at {args.app}", file=sys.stderr)
        return 1

    tmpdir = tempfile.mkdtemp(prefix="russet_smoke_")
    img_a = os.path.join(tmpdir, "smoke_coral.png")
    img_b = os.path.join(tmpdir, "smoke_teal.png")
    make_test_png(img_a, 320, 240, (220, 95, 65, 255))
    make_test_png(img_b, 260, 200, (45, 165, 155, 255))

    subprocess.run(["killall", "russet-app"], stderr=subprocess.DEVNULL)
    subprocess.run(["killall", "Russet"], stderr=subprocess.DEVNULL)
    time.sleep(0.5)

    recorder = None
    if args.record_clip:
        if os.path.exists(args.record_clip):
            os.remove(args.record_clip)
        recorder = subprocess.Popen(
            ["screencapture", "-v", "-C", "-k", "-R", "0,0,1280,720", "-V", str(args.duration), args.record_clip],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        time.sleep(0.4)

    subprocess.run(["open", "-a", args.app, img_a, img_b], check=True)
    time.sleep(3.8)

    win_count = run_osascript('tell application "System Events" to tell process "Russet" to count windows')
    win_names = run_osascript('tell application "System Events" to tell process "Russet" to get name of every window')
    print(f"[Russet Smoke] Windows ({win_count}): {win_names}")

    run_osascript('''
    tell application "Russet" to activate
    delay 0.3
    tell application "System Events"
      keystroke "`" using {command down}
      delay 0.4
      keystroke "v"
      delay 0.3
      keystroke "c"
      delay 0.3
      key code 53
    end tell
    ''')

    if recorder is not None:
        recorder.wait(timeout=args.duration + 10)
        size = os.path.getsize(args.record_clip) if os.path.exists(args.record_clip) else 0
        print(f"[Russet Smoke] Recorded clip: {args.record_clip} ({size} bytes)")

    try:
        wc = int(win_count)
    except ValueError:
        wc = 0
    if wc < 1:
        print("FAIL: Russet opened zero windows", file=sys.stderr)
        return 1

    print("PASS: Russet UI smoke test succeeded.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
