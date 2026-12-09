mod lobby;
mod poll;
mod ratings;
mod session;
mod workers;

use p6_tetris_server::protocol::invalid;
use std::{env, fs, io, path::PathBuf, process::ExitCode};

const USAGE: &str =
    "tetris-server [--bind IP] [--port PORT] [--mode multi-process|threads|async] [--resources DIR]
              [--trace-dir DIR] [--tick-stats DIR] [--max-game-ticks N]
              [--leaderboard FILE] [--match-stats FILE]";

#[derive(Clone, Copy)]
enum Mode {
    Processes,
    Threads,
    Async,
}

#[derive(Clone)]
struct Config {
    resources: PathBuf,
    bind: std::net::IpAddr,
    port: u16,
    mode: Mode,
    trace_dir: Option<PathBuf>,
    tick_stats: Option<PathBuf>,
    match_stats: Option<PathBuf>,
    leaderboard: PathBuf,
    max_ticks: u64,
}

fn run() -> io::Result<()> {
    let mut cfg = Config {
        resources: "resources".into(),
        bind: std::net::Ipv4Addr::UNSPECIFIED.into(),
        port: 4414,
        mode: Mode::Threads,
        max_ticks: 18000,
        trace_dir: None,
        tick_stats: None,
        match_stats: None,
        leaderboard: "leaderboard.jsonl".into(),
    };
    let mut args = env::args().skip(1);
    let mut worker = None;
    while let Some(flag) = args.next() {
        if flag == "--help" || flag == "-h" {
            println!("{USAGE}");
            return Ok(());
        }
        let value = args
            .next()
            .ok_or_else(|| invalid(format!("missing value for {flag}")))?;
        match flag.as_str() {
            "--resources" => cfg.resources = value.into(),
            "--bind" => cfg.bind = value.parse().map_err(|_| invalid("invalid bind address"))?,
            "--port" => cfg.port = value.parse().map_err(invalid_arg)?,
            "--mode" => {
                cfg.mode = match value.as_str() {
                    "multi-process" => Mode::Processes,
                    "threads" => Mode::Threads,
                    "async" => Mode::Async,
                    _ => return Err(invalid(USAGE)),
                }
            }
            "--trace-dir" => cfg.trace_dir = Some(value.into()),
            "--tick-stats" => cfg.tick_stats = Some(value.into()),
            "--match-stats" => cfg.match_stats = Some(value.into()),
            "--leaderboard" => cfg.leaderboard = value.into(),
            "--max-game-ticks" => {
                cfg.max_ticks = value.parse().map_err(invalid_arg)?;
                if cfg.max_ticks == 0 {
                    return Err(invalid("max-game-ticks must be positive"));
                }
            }
            "--game-worker" => worker = Some(value),
            _ => return Err(invalid(USAGE)),
        }
    }
    if let Some(id) = worker {
        return workers::child(cfg, &id);
    }
    for dir in [&cfg.trace_dir, &cfg.tick_stats].into_iter().flatten() {
        fs::create_dir_all(dir)?;
    }
    if let (Some(a), Some(b)) = (&cfg.trace_dir, &cfg.tick_stats)
        && a.canonicalize()? == b.canonicalize()?
    {
        return Err(invalid(
            "trace-dir and tick-stats require distinct directories",
        ));
    }
    lobby::serve(cfg)
}

fn invalid_arg(e: std::num::ParseIntError) -> io::Error {
    invalid(e.to_string())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("tetris-server: {err}");
            ExitCode::FAILURE
        }
    }
}
