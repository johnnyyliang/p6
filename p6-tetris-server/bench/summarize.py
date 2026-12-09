#!/usr/bin/env python3
"""Summarize a run's tick files, tab-separated matches, and optional Linux samples."""
import argparse
from collections import Counter
import csv
import json
import math
from pathlib import Path


def quantiles(counts):
    total = sum(counts.values())
    if not total:
        return {}
    result = {}
    ordered = sorted(counts.items())
    for label, fraction in (("p50", 0.50), ("p95", 0.95), ("p99", 0.99)):
        seen = 0
        for value, freq in ordered:
            seen += freq
            if seen >= math.ceil(fraction * total):
                result[label] = value
                break
    return result


def summarize(ticks, matches, samples=None):
    intervals, lateness, queues = Counter(), Counter(), Counter()
    count = 0
    fun_sum = 0.0
    for path in ticks.glob("*.txt"):
        with path.open() as file:
            for line in file:
                _, interval, late = map(int, line.split())
                intervals[interval] += 1
                lateness[late] += 1
    with matches.open() as file:
        for row in csv.reader(file, delimiter="\t"):
            queues.update(map(int, row[5:7]))
            fun_sum += float(row[7])
            count += 1
    result = dict(matches=count, intervals=sum(intervals.values()), tick_interval_us=quantiles(intervals),
                  tick_lateness_us=quantiles(lateness), queue_us=quantiles(queues),
                  mean_fun=round(fun_sum / count, 5) if count else None)
    if samples:
        with samples.open() as file:
            rows = list(csv.DictReader(file))
        if rows:
            result["peak_pss_kib"] = max(int(row["pss_kib"]) for row in rows)
            durations = [float(row.get("sample_s", 1)) for row in rows]
            cpu = sum(float(row["cpu_percent"]) * dt for row, dt in zip(rows, durations))
            result["mean_cpu_percent"] = round(cpu / sum(durations), 2)
    return result


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("ticks", type=Path)
    cli.add_argument("matches", type=Path)
    cli.add_argument("--samples", type=Path)
    args = cli.parse_args()
    print(json.dumps(summarize(args.ticks, args.matches, args.samples), indent=2))
