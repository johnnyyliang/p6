use super::{
    Config,
    poll::{descriptor, wait},
    ratings::{Ratings, expected},
    session::{Outcome, Output},
    workers::Workers,
};
use p6_tetris_server::protocol::{Lines, valid_username};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    net::{TcpListener, TcpStream},
    os::{
        fd::{AsRawFd, RawFd},
        unix::net::UnixStream,
    },
    time::{Duration, Instant},
};

type Ticket = (Instant, RawFd);

#[derive(Clone)]
struct Entry {
    name: String,
    elo: i32,
    ticket: Ticket,
}

#[derive(Default)]
struct Queue {
    age: BTreeSet<Ticket>,
    by_rating: BTreeMap<i32, BTreeSet<Ticket>>,
}

impl Queue {
    fn add(&mut self, entry: &Entry) {
        self.age.insert(entry.ticket);
        self.by_rating
            .entry(entry.elo)
            .or_default()
            .insert(entry.ticket);
    }

    fn remove(&mut self, entry: &Entry) {
        self.age.remove(&entry.ticket);
        if let Some(tickets) = self.by_rating.get_mut(&entry.elo) {
            tickets.remove(&entry.ticket);
            if tickets.is_empty() {
                self.by_rating.remove(&entry.elo);
            }
        }
    }

    fn opponent(&self, entry: &Entry, now: Instant) -> Option<RawFd> {
        let below = self.by_rating.range(..entry.elo).next_back();
        let above = self.by_rating.range(entry.elo..).next();
        let (gap, ticket) = below
            .into_iter()
            .chain(above)
            .map(|(rating, tickets)| (entry.elo.abs_diff(*rating), *tickets.first().unwrap()))
            .min()?;
        let age = now.duration_since(entry.ticket.0);
        let window = 32 + age.as_millis() / 5;
        (age >= Duration::from_secs(2) || u128::from(gap) <= window).then_some(ticket.1)
    }
}

struct Client {
    socket: TcpStream,
    lines: Lines,
    output: Output,
    waiting: Option<Entry>,
}

struct Match {
    control: UnixStream,
    names: [String; 2],
}

struct Lobby {
    listener: TcpListener,
    accept_after: Instant,
    clients: HashMap<RawFd, Client>,
    games: HashMap<RawFd, Match>,
    busy: HashSet<String>,
    queue: Queue,
    ratings: Ratings,
    workers: Workers,
    metrics: Option<File>,
}

impl Lobby {
    fn accept(&mut self) -> io::Result<()> {
        for _ in 0..128 {
            let socket = match self.listener.accept() {
                Ok((s, _)) => s,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::ConnectionAborted => continue,
                Err(e) if matches!(e.raw_os_error(), Some(libc::EMFILE | libc::ENFILE)) => {
                    // Keep serving existing sockets until a descriptor becomes available.
                    self.accept_after = Instant::now() + Duration::from_millis(100);
                    break;
                }
                Err(e) => return Err(e),
            };
            socket.set_nonblocking(true)?;
            socket.set_nodelay(true)?;
            self.clients.insert(
                socket.as_raw_fd(),
                Client {
                    socket,
                    lines: Lines::default(),
                    output: Output::default(),
                    waiting: None,
                },
            );
        }
        Ok(())
    }

    fn command(&mut self, client: &mut Client, line: &str) -> io::Result<()> {
        if client.waiting.is_none() {
            if let Some(name) = line.strip_prefix("REGISTER ")
                && valid_username(name)
                && self.ratings.register(name)?
            {
                client.output.push("OK\n");
                return Ok(());
            }
            if line == "LEADERBOARD" {
                client.output.push(&self.ratings.leaderboard());
                return Ok(());
            }
            if let Some(name) = line.strip_prefix("MATCHMAKE ")
                && let Some(elo) = self.ratings.elo(name)
                && self.busy.insert(name.to_owned())
            {
                client.waiting = Some(Entry {
                    name: name.to_owned(),
                    elo,
                    ticket: (Instant::now(), client.socket.as_raw_fd()),
                });
                client.output.push("QUEUING\n");
                return Ok(());
            }
        }
        client.output.push("ERR\n");
        Ok(())
    }

    fn service(&mut self, fd: RawFd, flags: i16) -> io::Result<()> {
        let mut client = self.clients.remove(&fd).unwrap();
        if let Some(entry) = &client.waiting {
            self.queue.remove(entry);
        }
        let mut gone = false;
        if flags & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0 {
            let mut buf = [0; 2048];
            match client.socket.read(&mut buf) {
                Ok(0) => gone = true,
                Ok(n) => {
                    let mut lines = std::mem::take(&mut client.lines);
                    let mut error = Ok(());
                    lines.feed(&buf[..n], |line| {
                        if error.is_ok() {
                            error = self.command(&mut client, line);
                        }
                    });
                    error?;
                    client.lines = lines;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                Err(_) => gone = true,
            }
        }
        if !gone && client.output.flush(|buf| client.socket.write(buf)).is_err() {
            gone = true;
        }
        if let Some(entry) = &client.waiting {
            if gone {
                self.busy.remove(&entry.name);
            } else if !client.output.pending() {
                self.queue.add(entry);
            }
        }
        if !gone {
            self.clients.insert(fd, client);
        }
        Ok(())
    }

    fn pair(&mut self) -> io::Result<()> {
        let mut deferred = Vec::new();
        while self.queue.age.len() >= 2 {
            let now = Instant::now();
            let &(_, fd) = self.queue.age.first().unwrap();
            let first = self.clients[&fd].waiting.as_ref().unwrap().clone();
            self.queue.remove(&first);
            let Some(other) = self.queue.opponent(&first, now) else {
                deferred.push(first);
                continue;
            };
            let second = self.clients[&other].waiting.as_ref().unwrap().clone();
            self.queue.remove(&second);
            let sockets = [fd, other].map(|fd| self.clients.remove(&fd).unwrap().socket);
            let id = format!("{:032x}", rand::random::<u128>());
            let entries = [first, second];
            match self.workers.launch(sockets, &id) {
                Ok(control) => {
                    if let Some(metrics) = &mut self.metrics {
                        let [a, b] = &entries;
                        let fun = 1.0 - (2.0 * expected(a.elo, b.elo) - 1.0).abs();
                        let row = format!(
                            "{id}\t{}\t{}\t{}\t{}\t{}\t{}\t{fun:.6}\n",
                            a.name,
                            b.name,
                            a.elo,
                            b.elo,
                            (now - a.ticket.0).as_micros(),
                            (now - b.ticket.0).as_micros()
                        );
                        metrics.write_all(row.as_bytes())?;
                    }
                    self.games.insert(
                        control.as_raw_fd(),
                        Match {
                            control,
                            names: entries.map(|e| e.name),
                        },
                    );
                }
                Err(e) => {
                    for entry in entries {
                        self.busy.remove(&entry.name);
                    }
                    eprintln!("starting game {id}: {e}");
                }
            }
        }
        for entry in deferred {
            self.queue.add(&entry);
        }
        Ok(())
    }

    fn result(&mut self, fd: RawFd) -> io::Result<()> {
        let mut game = self.games.remove(&fd).unwrap();
        let mut code = [0];
        match game.control.read(&mut code) {
            Ok(1) if Outcome::decode(code[0]).is_some() => {
                self.ratings
                    .finish(game.names.clone(), Outcome::decode(code[0]).unwrap())?;
                // The worker publishes GAMEOVER only after both ratings are visible.
                let _ = game.control.write_all(b"K");
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                self.games.insert(fd, game);
                return Ok(());
            }
            _ => eprintln!(
                "game worker stopped before reporting a result for {:?}",
                game.names
            ),
        }
        for name in game.names {
            self.busy.remove(&name);
        }
        Ok(())
    }

    fn run(&mut self) -> io::Result<()> {
        let batch = Duration::from_millis(40);
        let mut next_match = Instant::now() + batch;
        loop {
            let mut fds = Vec::with_capacity(1 + self.games.len() + self.clients.len());
            if Instant::now() >= self.accept_after {
                fds.push(descriptor(&self.listener, false));
            }
            fds.extend(self.games.values().map(|g| descriptor(&g.control, false)));
            for c in self.clients.values() {
                let mut fd = descriptor(&c.socket, c.output.pending());
                if c.output.len() >= 65536 {
                    fd.events &= !libc::POLLIN;
                }
                fds.push(fd);
            }
            wait(
                &mut fds,
                next_match.saturating_duration_since(Instant::now()),
            )?;
            for fd in fds.into_iter().filter(|fd| fd.revents != 0) {
                if fd.fd == self.listener.as_raw_fd() {
                    self.accept()?;
                } else if self.games.contains_key(&fd.fd) {
                    self.result(fd.fd)?;
                } else {
                    self.service(fd.fd, fd.revents)?;
                }
            }
            let now = Instant::now();
            if now >= next_match {
                self.workers.reap();
                self.pair()?;
                next_match = now + batch;
            }
        }
    }
}

pub fn serve(cfg: Config) -> io::Result<()> {
    let ratings = Ratings::open(&cfg.leaderboard)?;
    let workers = Workers::new(&cfg)?;
    let metrics = cfg
        .match_stats
        .as_ref()
        .map(|path| OpenOptions::new().create(true).append(true).open(path))
        .transpose()?;
    let listener = TcpListener::bind((cfg.bind, cfg.port))?;
    listener.set_nonblocking(true)?;
    eprintln!("Listening on {}", listener.local_addr()?);
    Lobby {
        listener,
        accept_after: Instant::now(),
        clients: HashMap::new(),
        games: HashMap::new(),
        busy: HashSet::new(),
        queue: Queue::default(),
        ratings,
        workers,
        metrics,
    }
    .run()
}
