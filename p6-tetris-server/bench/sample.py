#!/usr/bin/env python3
"""Sample a Linux server and its game processes using unprivileged /proc data."""
import argparse
import csv
import os
from pathlib import Path
import sys
import time


def processes(root):
    todo = [root]
    while todo:
        pid = todo.pop()
        base = Path(f"/proc/{pid}")
        try:
            stat = (base / "stat").read_text().rsplit(")", 1)[1].split()
            with (base / "smaps_rollup").open() as file:
                pss = next(int(line.split()[1]) for line in file if line.startswith("Pss:"))
            # Only the lobby forks. Children of its main thread are game workers.
            children = (base / f"task/{pid}/children").read_text().split()
        except (FileNotFoundError, ProcessLookupError, StopIteration):
            continue
        todo.extend(map(int, children))
        # utime, stime, cutime and cstime. Reaped workers are included in
        # their parent's child times, so short games still contribute CPU.
        yield sum(map(int, stat[11:15])), pss


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pid", type=int)
    parser.add_argument("--interval", type=float, default=1)
    args = parser.parse_args()
    if not Path("/proc/self/smaps_rollup").exists() or args.interval <= 0:
        parser.error("run on Linux with smaps_rollup and a positive sampling interval")
    writer = csv.writer(sys.stdout)
    writer.writerow(["elapsed_s", "processes", "pss_kib", "cpu_percent", "sample_s"])
    clock = os.sysconf("SC_CLK_TCK")
    start = time.monotonic()
    previous = None
    while True:
        rows = list(processes(args.pid))
        if not rows:
            return
        now = time.monotonic()
        cpu = sum(row[0] for row in rows) / clock
        if previous:
            duration = now - previous[0]
            pct = 100 * (cpu - previous[1]) / duration
            writer.writerow([round(now - start, 3), len(rows), sum(r[1] for r in rows),
                             round(pct, 2), round(duration, 6)])
            sys.stdout.flush()
        previous = now, cpu
        time.sleep(args.interval)


if __name__ == "__main__":
    main()
