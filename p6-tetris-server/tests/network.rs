use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("tetris-{:032x}", rand::random::<u128>()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Server {
    child: Child,
    addr: String,
}
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    fn start(mode: &str, dir: &Path) -> Self {
        Self::launch(Self::command(mode, dir))
    }

    fn command(mode: &str, dir: &Path) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tetris-server"));
        command
            .args([
                "--mode",
                mode,
                "--port",
                "0",
                "--bind",
                "127.0.0.1",
                "--resources",
                "resources",
                "--max-game-ticks",
                "20",
                "--leaderboard",
            ])
            .arg(dir.join("ratings"))
            .arg("--trace-dir")
            .arg(dir.join("traces"))
            .arg("--tick-stats")
            .arg(dir.join("ticks"))
            .arg("--match-stats")
            .arg(dir.join("matches"))
            .stderr(Stdio::piped());
        command
    }

    fn launch(mut command: Command) -> Self {
        let mut child = command.spawn().unwrap();
        let mut line = String::new();
        BufReader::new(child.stderr.as_mut().unwrap())
            .read_line(&mut line)
            .unwrap();
        let Some(addr) = line.trim_end().strip_prefix("Listening on ") else {
            panic!("server startup: {line}");
        };
        Self {
            child,
            addr: addr.to_owned(),
        }
    }

    fn connect(&self) -> Conn {
        let s = TcpStream::connect(&self.addr).unwrap();
        s.set_nodelay(true).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        Conn(BufReader::new(s))
    }
    fn client(&self, args: &[&str]) -> Child {
        Command::new(env!("CARGO_BIN_EXE_tetris-client"))
            .args(["--server", &self.addr])
            .args(args)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    }
}

struct Conn(BufReader<TcpStream>);
impl Conn {
    fn send(&mut self, msg: &str) {
        self.0.get_mut().write_all(msg.as_bytes()).unwrap();
    }
    fn line(&mut self) -> String {
        let mut s = String::new();
        assert!(self.0.read_line(&mut s).unwrap() > 0);
        s.trim_end().into()
    }
    fn request(&mut self, message: &str, expected: &str) {
        self.send(message);
        assert_eq!(self.line(), expected);
    }
}

fn exercise(mode: &str) {
    let dir = Temp::new();
    let server = Server::start(mode, &dir.0);
    let _idle = server.connect();
    let mut admin = server.connect();
    admin.request("REGISTER name with spaces\n", "ERR");
    admin.request(&format!("{}\n", "x".repeat(8192)), "ERR");
    admin.request("MATCHMAKE alice\n", "ERR");
    admin.send("REGIS");
    admin.request("TER alice\n", "OK");
    admin.request("REGISTER alice\n", "ERR");
    admin.request("REGISTER bob\n", "OK");
    let mut abandoned = server.connect();
    abandoned.request("MATCHMAKE bob\n", "QUEUING");
    admin.request("MATCHMAKE bob\n", "ERR");
    drop(abandoned);
    let mut a = server.connect();
    a.request("MATCHMAKE alice\n", "QUEUING");
    let mut b = server.connect();
    // Disconnect notification and a new connection can reach the lobby in either order.
    loop {
        b.send("MATCHMAKE bob\n");
        if b.line() == "QUEUING" {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let sa = a.line();
    let sb = b.line();
    assert_eq!(
        sa.strip_prefix("GAME_START 0 ")
            .unwrap()
            .parse::<u64>()
            .unwrap(),
        sb.strip_prefix("GAME_START 1 ")
            .unwrap()
            .parse::<u64>()
            .unwrap()
    );
    admin.request("MATCHMAKE alice\n", "ERR");
    a.send("INPUT X\nINPUT L\nINPUT H\n");
    let mut trace = [String::new(), String::new()];
    for k in 0..20 {
        let frame = a.line();
        assert_eq!(frame, b.line());
        let fields: Vec<_> = frame.split(' ').collect();
        assert_eq!(&fields[..2], &["FRAME", &k.to_string()]);
        trace[0].push_str(fields[2]);
        trace[1].push_str(fields[3]);
    }
    assert_eq!(trace[0].matches('L').count(), 1);
    assert!(!trace[0].contains('H'));
    assert_eq!(trace[1], "E".repeat(20));
    assert_eq!(a.line(), "GAMEOVER DRAW");
    assert_eq!(b.line(), "GAMEOVER DRAW");
    let file = fs::read_dir(dir.0.join("traces"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .file_name();
    assert_eq!(
        fs::read_to_string(dir.0.join("traces").join(&file)).unwrap(),
        format!("{}\n{}\n", trace[0], trace[1])
    );
    let stats = fs::read_to_string(dir.0.join("ticks").join(file)).unwrap();
    assert_eq!(stats.lines().count(), 19);
    for (i, line) in stats.lines().enumerate() {
        let values: Vec<i64> = line.split(' ').map(|x| x.parse().unwrap()).collect();
        assert_eq!(values.len(), 3);
        assert_eq!(values[0], i as i64 + 1);
        assert!(values[1] >= 0);
    }
    let mut a = server.connect();
    let mut b = server.connect();
    a.request("MATCHMAKE alice\n", "QUEUING");
    b.request("MATCHMAKE bob\n", "QUEUING");
    assert!(a.line().starts_with("GAME_START "));
    assert!(b.line().starts_with("GAME_START "));
    drop(b);
    let mut msg = a.line();
    while msg.starts_with("FRAME ") {
        msg = a.line();
    }
    assert_eq!(msg, "GAMEOVER WIN");
    admin.request("LEADERBOARD\n", "LEADERBOARD 2");
    assert_eq!(admin.line(), "1 alice 1016 1 0 1");
    assert_eq!(admin.line(), "2 bob 984 0 1 1");
    drop(server);
    let server = Server::start(mode, &dir.0);
    let output = server.client(&["leaderboard"]).wait_with_output().unwrap();
    assert!(output.status.success());
    assert_eq!(
        output.stdout,
        b"LEADERBOARD 2\n1 alice 1016 1 0 1\n2 bob 984 0 1 1\n"
    );
    let c = server
        .client(&["register", "--username", "zed"])
        .wait_with_output()
        .unwrap();
    assert!(c.status.success());
    let good = server.client(&["matchmake", "--username", "zed"]);
    let bad = server.client(&["matchmake", "--username", "bob", "--bot", "bad-bot"]);
    for (child, expected) in [(good, "GAMEOVER WIN\n"), (bad, "GAMEOVER LOSE\n")] {
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        assert!(
            String::from_utf8(output.stdout)
                .unwrap()
                .ends_with(expected)
        );
    }
}

#[test]
fn thread_server() {
    exercise("threads");
}
#[test]
fn process_server() {
    exercise("multi-process");
}
#[test]
fn async_server() {
    exercise("async");
}

#[test]
fn descriptor_exhaustion_preserves_existing_connections() {
    let dir = Temp::new();
    let mut command = Server::command("threads", &dir.0);
    // Limit only the child server, so the test client can fill its accept queue.
    unsafe {
        command.pre_exec(|| {
            let limit = libc::rlimit {
                rlim_cur: 32,
                rlim_max: 32,
            };
            if libc::setrlimit(libc::RLIMIT_NOFILE, &limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let server = Server::launch(command);
    let mut admin = server.connect();
    admin.request("REGISTER alice\n", "OK");
    let idle: Vec<_> = (0..40).map(|_| server.connect()).collect();
    admin.request("LEADERBOARD\n", "LEADERBOARD 1");
    assert_eq!(admin.line(), "1 alice 1000 0 0 0");
    drop(idle);
    server.connect().request("REGISTER bob\n", "OK");
}

#[test]
fn client_uses_its_assigned_seat_and_the_applied_actions() {
    use p6_tetris_server::{
        game::Action,
        multiplayer::{Multiplayer, named_bot},
        resources::Resources,
    };
    for seat in 0..2 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_tetris-client"))
            .args([
                "--server",
                &listener.local_addr().unwrap().to_string(),
                "matchmake",
                "--username",
                "alice",
            ])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let (s, _) = listener.accept().unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut conn = Conn(BufReader::new(s));
        assert_eq!(conn.line(), "MATCHMAKE alice");
        conn.send(&format!("QUEUING\nGAME_START {seat} 42\n"));
        let resources = Resources::load(Path::new("resources")).unwrap();
        let mut bot = named_bot("good-bot", &resources).unwrap();
        let mut game = Multiplayer::new(resources);
        let frames = [(b'L', b'R'), (b'H', b'E'), (b'W', b'H'), (b'L', b'C')];
        for (k, (first, second)) in frames.into_iter().enumerate() {
            let next_move = char::from(game.bot_action(seat, &mut *bot));
            assert_eq!(conn.line(), format!("INPUT {next_move}"));
            game.tick([first, second].map(|b| Action::try_from(b).unwrap()));
            conn.send(&format!(
                "FRAME {k} {} {}\n",
                char::from(first),
                char::from(second)
            ));
        }
        assert_eq!(
            conn.line(),
            format!("INPUT {}", char::from(game.bot_action(seat, &mut *bot)))
        );
        conn.send("GAMEOVER DRAW\n");
        assert!(child.wait().unwrap().success());
    }
}
