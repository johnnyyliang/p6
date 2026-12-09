# Running the P6 experiments

Build the two binaries with `cargo build --release --locked` in the P6 directory on each machine. A local smoke test takes about 15 seconds per mode.

```sh
python3 bench/local.py --bots 10 --seconds 15
```

## Saved cloud measurements

`gce/summary.csv` contains measurements from two Debian 13 VMs in `us-central1-c`. Rows labeled `pilot` use 12-second workloads at 10 and 100 bots. Rows labeled `profile` cover separate instrumented 25-second workloads at 100 bots. The JSON files include percentile distributions and outcomes by bot strategy. The text profiles contain user-space CPU samples. Sample counts appear at the top of each profile and limit the precision of any bottleneck attribution.

The ten-packet ping averaged 0.179 ms and peaked at 0.830 ms. `gce/setup.json` records the release build and workload settings. The assignment's longer 30-minute experiments remain outstanding.

## Two-VM measurement

Use one Debian `c4d-highcpu-2` for the server and one for the clients in the same GCE zone and subnet. Record the zone, machine types, Rust version and number of client machines for each experiment. Check the private network path from the client VM with `ping -c 10 SERVER_PRIVATE_IP`. The assignment's RTT target is below 1 ms.

The following command runs on the **server VM**. Set `CLIENT_HOST` to the SSH destination for the client VM and `CLIENT_DIR` to its P6 directory. The client must be able to reach port 4414 on the server's private IP. The output directory must be new so each run starts with fresh Elo ratings.

```sh
SERVER_IP=10.0.0.2
CLIENT_HOST=client-vm
CLIENT_DIR=p6-tetris-server
MODE=threads
BOTS=10
RUN_DIR="runs/${MODE}-${BOTS}"
python3 bench/measure.py --bind "$SERVER_IP" --mode "$MODE" --out "$RUN_DIR" -- \
  ssh "$CLIENT_HOST" "$CLIENT_DIR/load-generator" "$BOTS" \
  --server "$SERVER_IP:4414" --seconds 1800
```

Run short pilots to find the saturation point, then use the 1,800-second workload at the chosen populations for each of `threads`, `multi-process` and `async`. The specified population sequence is 10, 100, 500, 1000, 2000, 5000, 7500 and 10000, stopping at the experimental upper bound. For multiple client VMs, supply a workload command that starts the generators concurrently and waits for all of them. Split the total bot count across VMs. Each generator assigns a unique name prefix.

## Recorded data

| File | Contents |
| --- | --- |
| `workload.log` | Client-side mean fraction queued or playing, peak active/playing bots, and completed bot sessions by strategy and outcome. Two playing bots make one game. |
| `samples.csv` | Linux samples of CPU time and proportional set size (PSS) across the server and its game children. CPU percent uses one logical core as 100%. |
| `matches.tsv` | Game ID, both usernames, starting Elo ratings, both queue times in microseconds, and predicted match fairness. |
| `ticks/<id>.txt` | Tick number, interval and signed lateness in microseconds, starting with tick 1. Tick 0 establishes the time origin. |
| `ratings.jsonl` | Registrations and game outcomes in commit order. |
| `summary.json` | Total matches, interval, lateness and queue percentiles, mean fairness, peak PSS and mean CPU use. |

The workload rotates through the P5 placement bot, a variant that occasionally hard-drops early, and a hard-drop-only bot. After each game a bot waits an exponential interval with mean one quarter of its preceding queue-plus-game duration. Compare the measured active fraction with the 80% target. The client stops counting completed sessions at the end of the workload. Games still in progress then end through disconnects and appear in server-side records.

Matchmaking considers the oldest waiting bot first and looks for the closest Elo. Its initial rating window is 32 points, widens by one point every 5 ms and opens completely after two seconds. The reported fairness score is `1 - abs(2 * expected_win_probability - 1)`; evenly rated bots score 1. It measures the matchmaker's prediction. Actual wins and losses are recorded separately.

To profile a bottleneck on Linux, use a separate pilot with the same population. The runner prints the lobby PID. Starting before clients queue includes future worker children in an inherited CPU profile.

```sh
perf record --inherit -F 99 -g -p "$SERVER_PID" -o tetris.perf -- sleep 30
perf report --stdio -i tetris.perf
```

The local runner measures summed RSS, which counts shared pages in each process. Use Linux PSS for cross-mode memory comparisons in the VM experiments. The sample window includes client registration and final result collection. Mark high client CPU, process limits, and missed workload occupancy in the run notes when interpreting a saturation point.
