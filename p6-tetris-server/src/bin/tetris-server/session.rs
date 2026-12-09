use crate::{
    Config,
    poll::{descriptor, wait},
};
use p6_tetris_server::{
    game::{Action, Game},
    multiplayer::Multiplayer,
    protocol::{Lines, action},
    resources::Resources,
};
use std::{
    fs::File,
    io::{self, BufWriter, Read, Write},
    net::{Shutdown, TcpStream},
    os::unix::net::UnixStream,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, Interest},
    net::TcpStream as AsyncTcp,
};

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub enum Outcome {
    First,
    Second,
    Draw,
}

impl Outcome {
    pub fn score(self) -> f64 {
        match self {
            Self::First => 1.0,
            Self::Second => 0.0,
            Self::Draw => 0.5,
        }
    }

    fn messages(self) -> [&'static str; 2] {
        match self {
            Self::First => ["WIN", "LOSE"],
            Self::Second => ["LOSE", "WIN"],
            Self::Draw => ["DRAW"; 2],
        }
    }

    fn code(self) -> u8 {
        match self {
            Self::First => b'0',
            Self::Second => b'1',
            Self::Draw => b'D',
        }
    }

    pub fn decode(byte: u8) -> Option<Self> {
        match byte {
            b'0' => Some(Self::First),
            b'1' => Some(Self::Second),
            b'D' => Some(Self::Draw),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct Output {
    bytes: Vec<u8>,
    pos: usize,
}

impl Output {
    pub fn push(&mut self, data: &str) {
        if self.pos > 4096 && self.pos >= self.bytes.len() / 2 {
            self.bytes.drain(..self.pos);
            self.pos = 0;
        }
        self.bytes.extend_from_slice(data.as_bytes());
    }
    pub fn pending(&self) -> bool {
        self.pos < self.bytes.len()
    }
    pub fn len(&self) -> usize {
        self.bytes.len() - self.pos
    }
    pub fn flush(&mut self, write: impl FnOnce(&[u8]) -> io::Result<usize>) -> io::Result<()> {
        if self.pending() {
            match write(&self.bytes[self.pos..]) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => self.pos += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                Err(e) => return Err(e),
            }
        }
        if self.pos == self.bytes.len() {
            self.bytes.clear();
            self.pos = 0;
        }
        Ok(())
    }
}

#[derive(Default)]
struct Player {
    lines: Lines,
    slot: Option<u8>,
    output: Output,
    gone: bool,
}

impl Player {
    fn read(&mut self, read: impl FnOnce(&mut [u8]) -> io::Result<usize>) {
        let mut buf = [0; 4096];
        match read(&mut buf) {
            Ok(0) => self.gone = true,
            Ok(n) => self.lines.feed(&buf[..n], |line| {
                if self.slot.is_none() {
                    self.slot = line.strip_prefix("INPUT ").and_then(action);
                }
            }),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
            Err(_) => self.gone = true,
        }
    }

    fn write(&mut self, write: impl FnOnce(&[u8]) -> io::Result<usize>) {
        if self.output.flush(write).is_err() {
            self.gone = true;
        }
    }
}

#[derive(Default)]
struct Recording {
    traces: Option<[Vec<u8>; 2]>,
    times: Option<Vec<Instant>>,
}

fn elapsed_ticks(n: u64) -> Duration {
    Duration::from_secs(n) / 60
}

impl Recording {
    fn finish(self, cfg: &Config, id: &str) {
        if let Err(e) = self.save(cfg, id) {
            eprintln!("saving game {id}: {e}");
        }
    }

    fn save(self, cfg: &Config, id: &str) -> io::Result<()> {
        if let (Some(dir), Some(traces)) = (&cfg.trace_dir, self.traces) {
            let mut file = BufWriter::new(File::create_new(dir.join(format!("{id}.txt")))?);
            for trace in traces {
                file.write_all(&trace)?;
                file.write_all(b"\n")?;
            }
            file.flush()?;
        }
        if let (Some(dir), Some(times)) = (&cfg.tick_stats, self.times) {
            let mut file = BufWriter::new(File::create_new(dir.join(format!("{id}.txt")))?);
            for (k, pair) in times.windows(2).enumerate() {
                let k = k + 1;
                let late = (pair[1] - times[0]).as_micros() as i128
                    - elapsed_ticks(k as u64).as_micros() as i128;
                writeln!(file, "{k} {} {late}", (pair[1] - pair[0]).as_micros())?;
            }
            file.flush()?;
        }
        Ok(())
    }
}

struct Session {
    players: [Player; 2],
    game: Multiplayer,
    recording: Recording,
    origin: Instant,
    tick: u64,
    limit: u64,
}

impl Session {
    fn new(cfg: &Config, resources: Arc<Resources>) -> Self {
        let seed: u64 = rand::random();
        let game = Multiplayer::new(resources);
        let players = std::array::from_fn(|i| {
            let mut player = Player::default();
            player.output.push(&format!("GAME_START {i} {seed}\n"));
            player
        });
        Self {
            game,
            players,
            tick: 0,
            origin: Instant::now(),
            limit: cfg.max_ticks,
            recording: Recording {
                traces: cfg.trace_dir.as_ref().map(|_| Default::default()),
                times: cfg.tick_stats.as_ref().map(|_| Vec::new()),
            },
        }
    }

    fn deadline(&self) -> Instant {
        self.origin + elapsed_ticks(self.tick + 1)
    }

    fn advance(&mut self, now: Instant) -> Option<Outcome> {
        match self.players.each_ref().map(|p| p.gone) {
            [true, true] => return Some(Outcome::Draw),
            [true, false] => return Some(Outcome::Second),
            [false, true] => return Some(Outcome::First),
            _ => (),
        }
        if now < self.deadline() {
            return None;
        }
        if let Some(times) = &mut self.recording.times {
            times.push(now);
        }
        let bytes = self
            .players
            .each_mut()
            .map(|p| p.slot.take().unwrap_or(b'E'));
        self.game.tick(bytes.map(|b| Action::try_from(b).unwrap()));
        if let Some(traces) = &mut self.recording.traces {
            for (trace, byte) in traces.iter_mut().zip(bytes) {
                trace.push(byte);
            }
        }
        let [a, b] = bytes.map(char::from);
        let frame = format!("FRAME {} {a} {b}\n", self.tick);
        for player in &mut self.players {
            player.output.push(&frame);
        }
        self.tick += 1;
        if self.tick == self.limit {
            return Some(Outcome::Draw);
        }
        match self.game.games.each_ref().map(Game::is_topped_out) {
            [true, true] => Some(Outcome::Draw),
            [true, false] => Some(Outcome::Second),
            [false, true] => Some(Outcome::First),
            _ => None,
        }
    }

    fn finish(&mut self, outcome: Outcome) {
        for (p, result) in self.players.iter_mut().zip(outcome.messages()) {
            p.output.push(&format!("GAMEOVER {result}\n"));
        }
    }

    fn pending(&self) -> bool {
        self.players.iter().any(|p| !p.gone && p.output.pending())
    }
}

fn confirm(control: &mut UnixStream, outcome: Outcome) -> io::Result<()> {
    control.write_all(&[outcome.code()])?;
    control.read_exact(&mut [0])?;
    Ok(())
}

pub fn run(
    sockets: [TcpStream; 2],
    mut control: UnixStream,
    cfg: &Config,
    resources: Arc<Resources>,
    id: &str,
) -> io::Result<()> {
    let mut game = Session::new(cfg, resources);
    let mut end = None;
    loop {
        let deadline = end.unwrap_or_else(|| game.deadline());
        let player_fd = |i: usize| {
            let p = &game.players[i];
            let mut fd = descriptor(&sockets[i], p.output.pending());
            if p.gone {
                fd.fd = -1;
            }
            fd
        };
        let mut parent = descriptor(&control, false);
        if end.is_some() {
            parent.fd = -1;
        }
        let mut fds = [player_fd(0), player_fd(1), parent];
        wait(&mut fds, deadline.saturating_duration_since(Instant::now()))?;
        let now = Instant::now();
        if fds[2].revents != 0 {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        for (i, fd) in fds[..2].iter().enumerate() {
            let mut socket = &sockets[i];
            let player = &mut game.players[i];
            if fd.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0 {
                player.read(|buf| socket.read(buf));
            }
            if fd.revents & libc::POLLOUT != 0 {
                player.write(|buf| socket.write(buf));
            }
        }
        if end.is_some() {
            if !game.pending() || now >= deadline {
                break;
            }
        } else if let Some(outcome) = game.advance(now) {
            std::mem::take(&mut game.recording).finish(cfg, id);
            confirm(&mut control, outcome)?;
            game.finish(outcome);
            end = Some(Instant::now() + Duration::from_secs(2));
        }
    }
    for s in sockets {
        let _ = s.shutdown(Shutdown::Write);
    }
    Ok(())
}

async fn ready(socket: &AsyncTcp, player: &Player) -> io::Result<tokio::io::Ready> {
    if player.gone {
        return std::future::pending().await;
    }
    let interest = if player.output.pending() {
        Interest::READABLE | Interest::WRITABLE
    } else {
        Interest::READABLE
    };
    socket.ready(interest).await
}

pub async fn run_async(
    sockets: [TcpStream; 2],
    control: UnixStream,
    cfg: Config,
    resources: Arc<Resources>,
    id: String,
) -> io::Result<()> {
    let [a, b] = sockets;
    let mut sockets = [AsyncTcp::from_std(a)?, AsyncTcp::from_std(b)?];
    control.set_nonblocking(true)?;
    let mut control = tokio::net::UnixStream::from_std(control)?;
    let mut game = Session::new(&cfg, resources);
    let mut end = None;
    loop {
        let deadline = end.unwrap_or_else(|| game.deadline());
        let event = tokio::select! {
            _ = tokio::time::sleep_until(deadline.into()) => None,
            r = ready(&sockets[0], &game.players[0]) => Some((0, r?)),
            r = ready(&sockets[1], &game.players[1]) => Some((1, r?)),
        };
        let now = Instant::now();
        if let Some((i, flags)) = event {
            let p = &mut game.players[i];
            if flags.is_readable() || flags.is_read_closed() {
                p.read(|buf| sockets[i].try_read(buf));
            }
            if flags.is_writable() || flags.is_write_closed() {
                p.write(|buf| sockets[i].try_write(buf));
            }
        }
        if end.is_some() {
            if !game.pending() || now >= deadline {
                break;
            }
        } else if let Some(outcome) = game.advance(now) {
            let recording = std::mem::take(&mut game.recording);
            if recording.times.is_some() || recording.traces.is_some() {
                let cfg = cfg.clone();
                let id = id.clone();
                tokio::task::spawn_blocking(move || recording.finish(&cfg, &id)).await?;
            }
            control.write_all(&[outcome.code()]).await?;
            control.read_u8().await?;
            game.finish(outcome);
            end = Some(Instant::now() + Duration::from_secs(2));
        }
    }
    for socket in &mut sockets {
        let _ = socket.shutdown().await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_out_on_final_tick_is_a_draw() {
        let resources = Resources::load(std::path::Path::new("resources")).unwrap();
        let mut reference = Multiplayer::new(resources.clone());
        let mut limit = 0;
        while !reference.games[0].is_topped_out() {
            reference.tick([Action::HardDrop, Action::Wait]);
            limit += 1;
        }
        let mut session = Session {
            players: Default::default(),
            game: Multiplayer::new(resources),
            recording: Default::default(),
            origin: Instant::now(),
            tick: 0,
            limit,
        };
        loop {
            session.players[0].slot = Some(b'H');
            if let Some(outcome) = session.advance(session.deadline()) {
                assert_eq!(session.tick, limit);
                assert!(session.game.games[0].is_topped_out());
                assert!(matches!(outcome, Outcome::Draw));
                break;
            }
        }
    }
}
