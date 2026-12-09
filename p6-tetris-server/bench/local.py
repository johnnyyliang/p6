#!/usr/bin/env python3
"""Run a same-host comparison with the release binaries; print one CSV row per run."""
import argparse
import csv
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

from summarize import summarize

ROOT = Path(__file__).resolve().parents[1]


def tree_rss(pid):
    # Snapshot RSS in KiB. Summed RSS double-counts shared pages in process mode.
    listing = subprocess.check_output(["ps", "-axo", "pid=,ppid=,rss="], text=True)
    return sum(int(rss) for line in listing.splitlines() for p, parent, rss in [line.split()]
               if int(p) == pid or int(parent) == pid)


def run(mode, n, seconds, work):
    ticks = work / "ticks"
    matches = work / "matches.tsv"
    server = subprocess.Popen(
        [ROOT / "target/release/tetris-server", "--resources", ROOT / "resources",
         "--mode", mode, "--bind", "127.0.0.1", "--port", "0", "--tick-stats", ticks,
         "--leaderboard", work / "ratings.jsonl", "--match-stats", matches],
        stderr=subprocess.PIPE, text=True)
    load = None
    try:
        startup = server.stderr.readline().strip()
        if not startup.startswith("Listening on "):
            raise RuntimeError(startup)
        address = startup.split()[-1]
        start = time.monotonic()
        load = subprocess.Popen([ROOT / "load-generator", str(n), "--server", address,
                                 "--seconds", str(seconds)], stdout=subprocess.PIPE, text=True)
        rss = 0
        while load.poll() is None:
            rss = max(rss, tree_rss(server.pid))
            time.sleep(0.25)
        if load.returncode:
            raise RuntimeError(f"load-generator exited with status {load.returncode}")
        summary = json.loads(load.stdout.read())
        # Let disconnects and the final round of child reaping reach the lobby.
        time.sleep(0.25)
    finally:
        if load and load.poll() is None:
            load.terminate()
            load.wait()
        server.terminate()
        _, status, usage = os.wait4(server.pid, 0)
        server.returncode = os.waitstatus_to_exitcode(status)
    wall = time.monotonic() - start
    qos = summarize(ticks, matches)
    return dict(mode=mode, bots=n, workload_s=seconds, matches=qos["matches"],
                peak_playing_bots=summary["peak_playing_bots"],
                mean_active_fraction=summary["mean_active_fraction"],
                peak_tree_rss_kib=rss, cpu_pct=round(100 * (usage.ru_utime + usage.ru_stime) / wall, 2),
                interval_p50_us=qos["tick_interval_us"].get("p50"), interval_p99_us=qos["tick_interval_us"].get("p99"),
                lateness_p99_us=qos["tick_lateness_us"].get("p99"), queue_p95_us=qos["queue_us"].get("p95"),
                mean_fun=qos["mean_fun"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bots", type=int, nargs="+", default=[10, 100])
    parser.add_argument("--seconds", type=float, default=15)
    args = parser.parse_args()
    writer = None
    for n in args.bots:
        for mode in ("threads", "multi-process", "async"):
            with tempfile.TemporaryDirectory() as tmp:
                row = run(mode, n, args.seconds, Path(tmp))
            if writer is None:
                writer = csv.DictWriter(sys.stdout, row)
                writer.writeheader()
            writer.writerow(row)
            sys.stdout.flush()
