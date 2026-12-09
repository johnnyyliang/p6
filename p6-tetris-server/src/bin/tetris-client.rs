use p6_tetris_server::{
    game::{Action, Game},
    multiplayer::{Multiplayer, named_bot},
    protocol::{action, invalid, valid_username},
    resources::Resources,
};
use rand::{Rng, SeedableRng};
use rand_xoshiro::Xoshiro128PlusPlus;
use std::{
    env,
    io::{self, BufRead, BufReader, Write},
    net::TcpStream,
    path::Path,
    process::ExitCode,
};

const USAGE: &str = "tetris-client --server HOST:PORT register --username NAME
tetris-client --server HOST:PORT leaderboard
tetris-client --server HOST:PORT matchmake --username NAME [--resources DIR] [--bot good-bot|mixed-bot|bad-bot]";

struct Connection(BufReader<TcpStream>);

impl Connection {
    fn send(&mut self, command: &str) -> io::Result<()> {
        writeln!(self.0.get_mut(), "{command}")
    }

    fn line(&mut self) -> io::Result<String> {
        let mut line = String::new();
        self.0.read_line(&mut line)?;
        if !line.ends_with('\n') {
            return Err(invalid("server closed before completing its reply"));
        }
        line.pop();
        Ok(line)
    }

    fn expect(&mut self, expected: &str) -> io::Result<()> {
        let reply = self.line()?;
        println!("{reply}");
        if reply == expected {
            Ok(())
        } else {
            Err(invalid(format!("expected {expected}, received {reply}")))
        }
    }

    fn play(&mut self, resources: Resources, bot_name: &str) -> io::Result<()> {
        let start = self.line()?;
        let fields: Vec<_> = start.split(' ').collect();
        let ["GAME_START", seat @ ("0" | "1"), seed] = fields.as_slice() else {
            return Err(invalid(format!("invalid game start: {start}")));
        };
        let seat = usize::from(*seat == "1");
        let seed = seed.parse().map_err(|_| invalid("invalid game seed"))?;
        let mut rng = Xoshiro128PlusPlus::seed_from_u64(seed);
        let mixed = bot_name == "mixed-bot";
        let mut bot =
            named_bot(if mixed { "good-bot" } else { bot_name }, &resources).map_err(invalid)?;
        let mut game = Multiplayer::new(resources);
        let mut tick = 0u64;
        println!("{start}");
        loop {
            if !game.games.iter().any(Game::is_topped_out) {
                let byte = if mixed && rng.next_u32().is_multiple_of(6) {
                    b'H'
                } else {
                    game.bot_action(seat, &mut *bot)
                };
                // A terminal FRAME may already be followed by GAMEOVER and a FIN.
                if let Err(error) = self.send(&format!("INPUT {}", char::from(byte)))
                    && !matches!(
                        error.kind(),
                        io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
                    )
                {
                    return Err(error);
                }
            }
            let line = self.line()?;
            let fields: Vec<_> = line.split(' ').collect();
            match fields.as_slice() {
                ["FRAME", number, first, second] if number.parse::<u64>().ok() == Some(tick) => {
                    let parse = |s| {
                        action(s)
                            .and_then(|b| Action::try_from(b).ok())
                            .ok_or_else(|| invalid("invalid frame action"))
                    };
                    game.tick([parse(first)?, parse(second)?]);
                    tick += 1;
                }
                [
                    "GAMEOVER" | "GAME_OVER",
                    "WIN" | "LOSE" | "LOSS" | "DRAW" | "TIE",
                ] => {
                    println!("{line}");
                    return Ok(());
                }
                _ => return Err(invalid(format!("unexpected game message: {line}"))),
            }
        }
    }
}

fn run() -> io::Result<()> {
    let mut args = env::args().skip(1);
    let mut server = None;
    let mut username = None;
    let mut command = None;
    let mut resources = String::from("resources");
    let mut bot = String::from("good-bot");
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .ok_or_else(|| invalid(format!("missing value for {arg}")))
        };
        match arg.as_str() {
            "--server" => server = Some(value()?),
            "--username" => username = Some(value()?),
            "--resources" => resources = value()?,
            "--bot" => bot = value()?,
            "register" | "leaderboard" | "matchmake" if command.is_none() => command = Some(arg),
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            _ => return Err(invalid(USAGE)),
        }
    }
    let command = command.ok_or_else(|| invalid(USAGE))?;
    let name = username.as_deref().unwrap_or("");
    if command != "leaderboard" && !valid_username(name) {
        return Err(invalid("invalid username"));
    }
    let stream = TcpStream::connect(server.ok_or_else(|| invalid(USAGE))?)?;
    stream.set_nodelay(true)?;
    let mut conn = Connection(BufReader::new(stream));
    match command.as_str() {
        "register" => {
            conn.send(&format!("REGISTER {name}"))?;
            conn.expect("OK")
        }
        "leaderboard" => {
            conn.send("LEADERBOARD")?;
            let header = conn.line()?;
            let n: usize = header
                .strip_prefix("LEADERBOARD ")
                .and_then(|n| n.parse().ok())
                .ok_or_else(|| invalid("invalid leaderboard header"))?;
            println!("{header}");
            for _ in 0..n {
                println!("{}", conn.line()?);
            }
            Ok(())
        }
        _ => {
            let resources = Resources::load(Path::new(&resources)).map_err(invalid)?;
            if (resources.config.width, resources.config.height) != (10, 20) {
                return Err(invalid("the P5 bot requires a 10 by 20 board"));
            }
            if !["good-bot", "mixed-bot", "bad-bot"].contains(&bot.as_str()) {
                return Err(invalid("unknown bot"));
            }
            conn.send(&format!("MATCHMAKE {name}"))?;
            conn.expect("QUEUING")?;
            conn.play(resources, &bot)
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
