"""Release replay, separate timing and allocator runs. All generated files stay in target."""
import argparse
import csv
from hashlib import sha256
from datetime import datetime, timezone
import json
from pathlib import Path
from statistics import median
import subprocess as sp
import time

from matrix import ROOT, HERE, FIXTURES
from compare import require

TARGET = ROOT / "target"


def measure(out, instrument):
    args = ["cargo", "build", "--release", "--offline", "--locked", "--example", "perf",
            "--manifest-path", HERE / "Cargo.toml", "--target-dir", TARGET]
    if instrument:
        args.extend(["--features", "allocation-count"])
    sp.run(args, cwd=ROOT, check=True)
    try:
        import psutil
    except ImportError:
        psutil = None
    path = out / ("alloc.csv" if instrument else "timing.csv")
    peak = 0
    with path.open("wb") as f, sp.Popen([TARGET / "release/examples/perf"], stdout=f) as proc:
        if psutil:
            try:
                handle = psutil.Process(proc.pid)
                while proc.poll() is None:
                    info = handle.memory_info()
                    peak = max(peak, getattr(info, "peak_wset", info.rss))
                    time.sleep(.02)
            except (psutil.NoSuchProcess, psutil.AccessDenied):
                pass
        require(proc.wait() == 0, "benchmark failed")
    with path.open() as f:
        return list(csv.DictReader(f)), peak


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--baseline", type=Path, help="previous perf.json")
    args = parser.parse_args()
    out = TARGET / "trice-simulator" / datetime.now(timezone.utc).strftime("perf-%Y%m%d-%H%M%S-%fZ")
    out.mkdir(parents=True)
    print(out, flush=True)
    results, peak = measure(out, False)
    calls, _ = measure(out, True)
    previous = json.loads(args.baseline.read_bytes()) if args.baseline else {}
    base = previous.get("cases", {})
    samples = {str(p.relative_to(FIXTURES)): sha256(p.read_bytes()).hexdigest()
               for p in sorted(FIXTURES.rglob("*")) if p.is_file()}
    if args.baseline:
        require(previous["batch"] == 4096 and previous.get("samples", samples) == samples,
                "fixture hashes or batch size changed")
    cases = {}
    require(len(calls) == 7 and len(results) == 35, "missing benchmark rows")
    for allocation in calls:
        name = allocation["case"]
        runs = [r for r in results if r["case"] == name]
        require(len(runs) == 5 and name not in cases, "case count")
        rate = median(int(r["bytes"])*1000/int(r["ns"]) for r in runs)
        row = {"MB_s": round(rate, 3), "records_s": round(median(
            int(r["records"])*1e9/int(r["ns"]) for r in runs)),
            "alloc_per_record": round(int(allocation["allocations"])/int(allocation["records"]), 4)}
        for key in ["p50", "p95", "p99", "first"]:
            row[key+"_us"] = round(median(int(r[key+"_ns"]) for r in runs)/1000, 2)
        if args.baseline:
            require(all(int(r[k]) == base[name][k] for r in runs for k in ("bytes", "records")),
                    "different work amount")
            row["change_pct"] = round((rate/base[name]["MB_s"]-1)*100, 2)
        print(name, row)
        cases[name] = dict(row, bytes=int(runs[0]["bytes"]), records=int(runs[0]["records"]))
    report = dict(cases=cases, peak_process_bytes=peak or None, batch=4096, samples=samples,
                  rustc=sp.check_output(["rustc", "--version"], cwd=ROOT).decode().strip(),
                  modified=bool(sp.check_output(["git", "status", "--porcelain", "--",
                                                 "crates/trice-protocol", "tools/trice-simulator"], cwd=ROOT)),
                  baseline=str(args.baseline) if args.baseline else None,
                  git=sp.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT).decode().strip())
    (out/"perf.json").write_text(json.dumps(report, indent=2), encoding="utf8")
    lines = ["# Trice Release 性能", "",
             f"每组预热一次，五轮中位数。批次上限 4096 B。工作集峰值 {peak or '未采集'} B。", "",
             "| 场景 | MB/s | 对比 | 条/s | 每条分配 | 首条 µs | P50 µs | P95 µs | P99 µs |",
             "|---|---:|---:|---:|---:|---:|---:|---:|---:|"]
    for name, r in cases.items():
        change = f"{r['change_pct']:+.2f}%" if args.baseline else "—"
        lines.append(f"| {name} | {r['MB_s']} | {change} | {r['records_s']} | {r['alloc_per_record']} | "
                     f"{r['first_us']} | {r['p50_us']} | {r['p95_us']} | {r['p99_us']} |")
    (out/"perf.md").write_text("\n".join(lines)+"\n", encoding="utf8")
    require(all(r["MB_s"] >= 6 and r.get("change_pct", 0) >= -5 for r in cases.values()),
            "throughput below 6 MB/s or regression over 5%")


if __name__ == "__main__":
    main()
