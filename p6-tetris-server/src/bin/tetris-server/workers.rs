use super::{Config, Mode, session};
use p6_tetris_server::{protocol::invalid, resources::Resources};
use std::{
    env, io,
    net::TcpStream,
    os::{
        fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    process::{Command, Stdio},
    sync::Arc,
    thread,
};

pub struct Workers {
    cfg: Config,
    resources: Arc<Resources>,
    runtime: Option<tokio::runtime::Runtime>,
}

impl Workers {
    pub fn new(cfg: &Config) -> io::Result<Self> {
        let runtime = match cfg.mode {
            Mode::Async => Some(
                tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()?,
            ),
            _ => None,
        };
        Ok(Self {
            cfg: cfg.clone(),
            resources: Arc::new(Resources::load(&cfg.resources).map_err(invalid)?),
            runtime,
        })
    }

    pub fn launch(&self, sockets: [TcpStream; 2], id: &str) -> io::Result<UnixStream> {
        let (parent, control) = UnixStream::pair()?;
        parent.set_nonblocking(true)?;
        let cfg = self.cfg.clone();
        let id = id.to_owned();
        match cfg.mode {
            Mode::Threads => {
                let resources = self.resources.clone();
                thread::Builder::new()
                    .name("tetris-game".into())
                    .spawn(move || {
                        if let Err(e) = session::run(sockets, control, &cfg, resources, &id) {
                            eprintln!("game {id}: {e}");
                        }
                    })?;
            }
            Mode::Async => {
                let resources = self.resources.clone();
                self.runtime.as_ref().unwrap().spawn(async move {
                    if let Err(e) = session::run_async(sockets, control, cfg, resources, id).await {
                        eprintln!("async game: {e}");
                    }
                });
            }
            Mode::Processes => {
                let [a, b] = sockets;
                let fd = control.as_raw_fd();
                let mut cmd = Command::new(env::current_exe()?);
                cmd.arg("--game-worker")
                    .arg(&id)
                    .env("TETRIS_RESULT_FD", fd.to_string())
                    .arg("--resources")
                    .arg(cfg.resources)
                    .arg("--max-game-ticks")
                    .arg(cfg.max_ticks.to_string())
                    .stdin(Stdio::from(OwnedFd::from(a)))
                    .stdout(Stdio::from(OwnedFd::from(b)));
                if let Some(dir) = cfg.trace_dir {
                    cmd.arg("--trace-dir").arg(dir);
                }
                if let Some(dir) = cfg.tick_stats {
                    cmd.arg("--tick-stats").arg(dir);
                }
                // Only this endpoint (and the two stdio sockets) survives exec.
                // fcntl is async-signal-safe, and control owns fd until spawn returns.
                unsafe {
                    cmd.pre_exec(move || {
                        if libc::fcntl(fd, libc::F_SETFD, 0) == -1 {
                            return Err(io::Error::last_os_error());
                        }
                        Ok(())
                    });
                }
                cmd.spawn()?; // The lobby reaps all exited children with waitpid.
            }
        }
        Ok(parent)
    }

    pub fn reap(&self) {
        if matches!(self.cfg.mode, Mode::Processes) {
            // This server's only children are game workers. WNOHANG also lets
            // a finished game flush its final messages while the lobby continues.
            while unsafe { libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) } > 0 {}
        }
    }
}

pub fn child(cfg: Config, id: &str) -> io::Result<()> {
    let fd: RawFd = env::var("TETRIS_RESULT_FD")
        .ok()
        .and_then(|s| s.parse().ok())
        .filter(|fd| *fd > 2)
        .ok_or_else(|| invalid("missing inherited game result socket"))?;
    // dup verifies that fd is open and gives this worker exclusive ownership of
    // the new descriptor. The inherited original closes when the worker exits.
    let copy = unsafe { libc::dup(fd) };
    if copy == -1 {
        return Err(io::Error::last_os_error());
    }
    let control = unsafe { UnixStream::from_raw_fd(copy) };
    let sockets = [
        io::stdin().as_fd().try_clone_to_owned()?,
        io::stdout().as_fd().try_clone_to_owned()?,
    ]
    .map(TcpStream::from);
    let resources = Resources::load(&cfg.resources).map_err(invalid)?;
    session::run(sockets, control, &cfg, Arc::new(resources), id)
}
