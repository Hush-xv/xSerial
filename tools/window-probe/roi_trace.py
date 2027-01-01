"""Supplementary WGC timing probe. Capture one HWND for two seconds, encode later.

Requires windows-capture and OpenCV. Pass PID HWND X Y WIDTH HEIGHT NEW_DIR --hz HZ.
Use on an isolated virtual-pair window with ARGUS_GPUI_FRAME_TRACE=1.
Run "compare OUTPUT_DIR/frames.json TRACE.txt" with that window's stdout.
QPC and WGC source timestamps are in 100 ns units. No inferred or repeated frames.
"""
import argparse
import ctypes as ct
import json
import math
import threading
import time
from pathlib import Path

import cv2
import numpy as np
from windows_capture import WindowsCapture


def distribution(gaps, hz):
    gaps = sorted(gaps)
    if not gaps:
        return None
    return dict(p95_ms=gaps[math.ceil(len(gaps) * .95) - 1], max_ms=gaps[-1],
                nonpositive=sum(x <= 0 for x in gaps),
                over_budget=sum(x > 1500 / hz for x in gaps))


def intervals(ticks, hz):
    return distribution(((y - x) / 10_000 for x, y in zip(ticks, ticks[1:])), hz)


def compare(report_path, trace_path):
    """Align callbacks and successful presents on QPC. WGC source times use deltas only."""
    report = json.loads(report_path.read_text(encoding="utf-8"))
    samples = report["samples"]
    hz = report["hz"]
    start, end = samples[0][1], samples[-1][1]
    action = report_path.with_name("action.json")
    if action.exists():
        marks = json.loads(action.read_text(encoding="utf-8"))
        start, end = marks[0], marks[-1]
        if not samples[0][1] <= start < end <= samples[-1][1]:
            raise ValueError("actions outside captured span")
    records = []
    before = after = False
    with trace_path.open(encoding="utf-8") as trace:
        for line in trace:
            if not line.startswith('{"event":"gpu-frame-trace"'):
                continue
            for stage, at, value in json.loads(line)["records"]:
                before |= at <= start
                after |= at >= end
                if start <= at <= end and stage in (0, 1, 2, 3, 4, 6, 81):
                    records.append((at, stage, value))
    if not before or not after:
        raise ValueError("trace does not bracket capture; wait for the next buffered batch")
    present = []
    draws = []
    gaps = []
    clocks = []
    paint = tile = scene = submit = None
    limit = 1500 / hz
    for at, stage, value in sorted(records):
        if stage == 0:
            clocks.append((at, value))
        elif stage == 1:
            paint = at
            tile = scene = submit = None
        elif stage == 2:
            paint = tile = scene = submit = None
        elif stage == 81 and paint is not None:
            tile = at
        elif stage == 6 and paint is not None:
            scene = at
        elif stage == 3 and paint is not None:
            submit = at
        elif stage == 4 and value:
            draw = (at - paint) / 10000 if paint is not None else None
            if draw is not None:
                draws.append(draw)
            if present and (at - present[-1]) / 10000 > limit:
                # A later clock signal can arrive inside a draw. Never subtract
                # that signal from an earlier paint start.
                prior = [q for q, _ in clocks if paint is not None and q <= paint]
                gaps.append(dict(at_ms=(at-start)/10000, gap_ms=(at-present[-1])/10000,
                                 paint_to_submit_ms=draw, clock_count=len(clocks),
                                 last_tile_to_scene_ms=(scene-tile)/10000 if tile and scene and tile <= scene else None,
                                 present_ms=(at-submit)/10000 if submit else None,
                                 last_clock_to_paint_ms=(paint-prior[-1])/10000 if prior else None,
                                 waits_ms=[(v >> 1)/1000 for _, v in clocks]))
            present.append(at)
            clocks.clear()
            paint = tile = scene = submit = None
    if len(present) < 2:
        raise ValueError("too few successful presents")
    frames = [(s, c, f) for s, c, f in samples if start <= c <= end]
    if len(frames) < 2:
        raise ValueError("too few callbacks")
    capture_gaps = []
    for (s0, c0, _), (s1, c1, _) in zip(frames, frames[1:]):
        if max(s1 - s0, c1 - c0) / 10000 > limit:
            capture_gaps.append(dict(at_ms=(c1-start)/10000, source_ms=(s1-s0)/10000,
                                     callback_ms=(c1-c0)/10000,
                                     submits_during_callback_gap=sum(c0 < t <= c1 for t in present)))
    print(json.dumps(dict(foreground=all(f for _, _, f in frames),
                          submits=len(present), callbacks=len(frames),
                          app=intervals(present, hz), paint=distribution(draws, hz),
                          source=intervals([s for s, _, _ in frames], hz),
                          callback=intervals([c for _, c, _ in frames], hz),
                          app_gaps=gaps, capture_gaps=capture_gaps)))


def main():
    import sys
    parser = argparse.ArgumentParser(description=__doc__)
    if sys.argv[1:2] == ["compare"]:
        parser.add_argument("frames", type=Path)
        parser.add_argument("trace", type=Path)
        args = parser.parse_args(sys.argv[2:])
        compare(args.frames, args.trace)
        return
    for name in ("pid", "hwnd", "x", "y", "width", "height"):
        parser.add_argument(name, type=int)
    parser.add_argument("out", type=Path)
    parser.add_argument("--hz", type=int, required=True, help="Measured display refresh rate")
    parser.add_argument("--full", action="store_true", help="Require exact window dimensions, reserve up to 1536 MiB")
    a = parser.parse_args()
    if not 1 <= a.hz <= 1000:
        parser.error("invalid display refresh rate")
    x, y, w, h = a.x, a.y, a.width, a.height
    if min(x, y) < 0 or min(w, h) <= 0:
        parser.error("invalid crop")
    capacity = min(360, (1536 << 20) // (4 * w * h)) if a.full else 360
    if a.full and (x or y or capacity < 2 * a.hz):
        parser.error("full capture requires origin (0,0) and two seconds within 1536 MiB")
    if not a.full and w * h > 384 * 1024:
        parser.error("crop above 384 Ki pixels")
    user = ct.windll.user32
    user.GetForegroundWindow.restype = ct.c_void_p
    hwnd = ct.c_void_p(a.hwnd)

    def valid():
        pid = ct.c_ulong()
        return (user.GetWindowThreadProcessId(hwnd, ct.byref(pid)) and pid.value == a.pid
                and user.IsWindowVisible(hwnd) and not user.IsIconic(hwnd))

    if not a.hwnd or not valid():
        parser.error("expected a visible window owned by PID")
    a.out.mkdir(exist_ok=False)
    # Commit the pages before READY, outside the capture callback.
    storage = np.empty((capacity, h, w, 4), dtype=np.uint8)
    storage.fill(0)
    capture = WindowsCapture(cursor_capture=False, window_hwnd=a.hwnd, minimum_update_interval=1)
    frames = []
    copy_us = []
    errors = []
    ready = threading.Event()
    stopping = threading.Event()
    shape = None

    @capture.event
    def on_frame_arrived(frame, control):
        nonlocal shape
        now = time.perf_counter_ns() // 100
        if stopping.is_set() or errors:
            return
        try:
            pixels = frame.frame_buffer
            if shape is None:
                shape = pixels.shape
            if pixels.shape != shape or y + h > shape[0] or x + w > shape[1] or not valid():
                raise RuntimeError("window changed or crop outside frame")
            if a.full and pixels.shape != (h, w, 4):
                raise RuntimeError("window size differs from requested full capture")
            if len(frames) >= capacity:
                raise RuntimeError("frame budget exceeded")
            foreground = user.GetForegroundWindow() == a.hwnd
            saved = storage[len(frames)]
            begin = time.perf_counter_ns()
            np.copyto(saved, pixels[y:y + h, x:x + w])
            copy_us.append((time.perf_counter_ns() - begin) / 1000)
            frames.append((frame.timespan, now, foreground, saved))
        except Exception as error:
            errors.append(error)
        if not ready.is_set():
            ready.set()

    @capture.event
    def on_closed():
        if not stopping.is_set():
            errors.append(RuntimeError("target closed"))
            ready.set()

    control = capture.start_free_threaded()
    try:
        if not ready.wait(5):
            raise RuntimeError("no frame")
        if not errors:
            print("READY", flush=True)
            time.sleep(2)
    finally:
        stopping.set()
        control.stop()
    if errors:
        raise errors[0]
    if len(frames) < 2 or not valid():
        raise RuntimeError("incomplete capture")
    for i, (_, _, _, pixels) in enumerate(frames):
        if not cv2.imwrite(str(a.out / f"{i:04}.png"), pixels, [cv2.IMWRITE_PNG_COMPRESSION, 1]):
            raise OSError("PNG encoding failed")
    # Includes idle frames. These diagnostics do not replace phased visual QA.
    report = dict(pid=a.pid, hwnd=a.hwnd, shape=shape, crop=[x, y, w, h], hz=a.hz,
                  copy_us=copy_us, foreground=all(row[2] for row in frames),
                  source=intervals([row[0] for row in frames], a.hz),
                  callback=intervals([row[1] for row in frames], a.hz),
                  samples=[[stamp, callback, active] for stamp, callback, active, _ in frames])
    (a.out / "frames.json").write_text(json.dumps(report), encoding="utf-8")
    print("Recorded", len(frames), "foreground", sum(row[2] for row in frames))


if __name__ == "__main__":
    main()
