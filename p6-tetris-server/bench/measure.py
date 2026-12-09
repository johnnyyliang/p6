#!/usr/bin/env python3
"""Record one server run while a supplied client workload executes."""
import argparse
import json
from pathlib import Path
import subprocess
import sys
import time

from summarize import summarize

ROOT = Path(__file__).resolve().parents[1]


def wait_for_start(server, log):
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        if server.poll() is not None:
            raise RuntimeError(f"server exited during startup; see {log}")
        if log.read_text().startswith("Listening on "):
            return
        time.sleep(0.05)
    raise RuntimeError(f"server startup timed out; see {log}")


def wait_for_results(directory, server):
    # The lobby journals a result after its worker has flushed the tick file.
    deadline = time.monotonic() + 30
    started = finished = 0
    with (directory / "matches.tsv").open() as matches, (directory / "ratings.jsonl").open() as ratings:
        while time.monotonic() < deadline:
            if server.poll() is not None:
                raise RuntimeError("server exited before all results were recorded")
            started += sum(1 for _ in matches)
            finished += sum("Game" in json.loads(line) for line in ratings)
            if started and started == finished:
                return
            time.sleep(0.1)
    raise RuntimeError(f"recorded {finished} results for {started} matches")


def measure(args):
    out = args.out.resolve()
    out.mkdir(parents=True)
    log = out / "server.log"
    ticks = out / "ticks"
    matches = out / "matches.tsv"
    samples = out / "samples.csv"
    with log.open("w") as errors, samples.open("w") as metrics:
        server = subprocess.Popen(
            [ROOT / "target/release/tetris-server", "--resources", ROOT / "resources",
             "--mode", args.mode, "--bind", args.bind, "--port", str(args.port),
             "--leaderboard", out / "ratings.jsonl", "--tick-stats", ticks, "--match-stats", matches],
            stderr=errors)
        sampler = None
        try:
            wait_for_start(server, log)
            print(f"Server PID {server.pid}. Recording to {out}", flush=True)
            sampler = subprocess.Popen([sys.executable, ROOT / "bench/sample.py", str(server.pid)],
                                       stdout=metrics)
            with (out / "workload.log").open("w") as workload:
                subprocess.run(args.command, stdout=workload, check=True)
            wait_for_results(out, server)
        finally:
            server.terminate()
            server.wait()
            if sampler is not None:
                sampler.wait(timeout=10)
    if sampler.returncode:
        raise RuntimeError(f"resource sampler exited with status {sampler.returncode}")
    result = summarize(ticks, matches, samples)
    if sum(1 for _ in ticks.glob("*.txt")) != result["matches"]:
        raise RuntimeError(f"tick files missing for one or more matches; see {log}")
    if "peak_pss_kib" not in result:
        raise RuntimeError("no CPU or memory samples; run the workload for at least two seconds")
    (out / "summary.json").write_text(json.dumps(result, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mode", choices=["threads", "multi-process", "async"], required=True)
    parser.add_argument("--bind", required=True, help="server VM private IP")
    parser.add_argument("--port", default=4414, type=int)
    parser.add_argument("--out", type=Path, required=True, help="new directory for this run")
    parser.add_argument("command", nargs=argparse.REMAINDER, help="workload command after --")
    args = parser.parse_args()
    if args.command[:1] == ["--"]:
        args.command.pop(0)
    if not args.command:
        parser.error("supply a workload command after --")
    if not Path("/proc/self/smaps_rollup").exists():
        parser.error("run on the Linux server VM with /proc/self/smaps_rollup available")
    try:
        measure(args)
    except (OSError, RuntimeError, subprocess.SubprocessError) as e:
        sys.exit(str(e))
