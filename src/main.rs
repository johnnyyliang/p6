use p5_tetris::{
    game::{Action, Game},
    multiplayer::{BOT_NAMES, Multiplayer, named_bot},
    resources::Resources,
};
use std::{
    env, fs,
    io::BufWriter,
    path::{Path, PathBuf},
    process::ExitCode,
};

const USAGE: &str = "Usage: p5_tetris [--resources <directory>] <mode>
  --simulate-inputs-single-player <file>
  --simulate-inputs-multi-player <file1> --simulate-inputs-multi-player <file2>
  --list-bots
  --trace-bot-run <bot1> <trace1> <bot2> <trace2>";

enum Mode {
    Single(PathBuf),
    Multi(Vec<PathBuf>),
    List,
    Trace {
        names: [String; 2],
        paths: [PathBuf; 2],
    },
}

fn read_inputs(path: &Path) -> Result<Vec<u8>, String> {
    let mut bytes = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    bytes.retain(|byte| !byte.is_ascii_whitespace());
    Ok(bytes)
}

fn open_traces(paths: &[PathBuf; 2]) -> Result<[BufWriter<fs::File>; 2], String> {
    let open = |path: &Path| {
        fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(|err| format!("{}: {err}", path.display()))
    };
    let files = [open(&paths[0])?, open(&paths[1])?];
    let [left, right] = paths.each_ref().map(fs::canonicalize);
    if left.map_err(|e| e.to_string())? == right.map_err(|e| e.to_string())? {
        return Err("each bot needs a separate trace file".into());
    }
    for (file, path) in files.iter().zip(paths) {
        file.set_len(0)
            .map_err(|err| format!("{}: {err}", path.display()))?;
    }
    Ok(files.map(BufWriter::new))
}

fn run() -> Result<(), String> {
    let mut args = env::args_os().skip(1).peekable();
    let mut mode = None;
    let mut resources = PathBuf::from("resources");
    while let Some(arg) = args.next() {
        let next_mode = match arg.to_str() {
            Some("--simulate-inputs-single-player") => {
                Mode::Single(args.next().ok_or("missing input file")?.into())
            }
            Some("--simulate-inputs-multi-player") => {
                let mut files = vec![PathBuf::from(args.next().ok_or("missing input file")?)];
                if args
                    .peek()
                    .is_some_and(|arg| !arg.to_string_lossy().starts_with('-'))
                {
                    files.push(args.next().unwrap().into());
                }
                if let Some(Mode::Multi(previous)) = &mut mode {
                    previous.extend(files);
                    continue;
                }
                Mode::Multi(files)
            }
            Some("--list-bots") => Mode::List,
            Some("--trace-bot-run") => {
                let mut player = || {
                    let name = args
                        .next()
                        .ok_or("missing bot name")?
                        .into_string()
                        .map_err(|_| "invalid bot name")?;
                    let path = args.next().ok_or("missing trace file")?.into();
                    Ok::<_, &str>((name, path))
                };
                let (name1, path1) = player()?;
                let (name2, path2) = player()?;
                Mode::Trace {
                    names: [name1, name2],
                    paths: [path1, path2],
                }
            }
            Some("--resources") => {
                resources = PathBuf::from(args.next().ok_or("missing resources directory")?);
                continue;
            }
            Some("--help" | "-h") => {
                println!("{USAGE}");
                return Ok(());
            }
            _ => return Err(format!("unknown argument: {}", arg.to_string_lossy())),
        };
        if mode.replace(next_mode).is_some() {
            return Err("choose one simulation mode".into());
        }
    }
    match mode.ok_or("missing --simulate-inputs-single-player or another mode (see --help)")? {
        Mode::List => println!("{}", BOT_NAMES.join("\n")),
        Mode::Single(path) => {
            let mut game = Game::new(Resources::load(&resources)?);
            for byte in read_inputs(&path)? {
                if game.is_topped_out() {
                    break;
                }
                game.tick(Action::try_from(byte)?);
            }
            print!("{}", game.serialize());
        }
        Mode::Multi(paths) => {
            let [left, right] = paths.as_slice() else {
                return Err("multiplayer simulation requires two input files".into());
            };
            let inputs = [read_inputs(left)?, read_inputs(right)?];
            let mut game = Multiplayer::new(Resources::load(&resources)?);
            for frame in 0..inputs[0].len().max(inputs[1].len()) {
                if game.games.iter().all(Game::is_topped_out) {
                    break;
                }
                let mut actions = [Action::Wait; 2];
                for (i, action) in actions.iter_mut().enumerate() {
                    if !game.games[i].is_topped_out()
                        && let Some(&byte) = inputs[i].get(frame)
                    {
                        *action = Action::try_from(byte)?;
                    }
                }
                game.tick(actions);
            }
            print!("{}", game.serialize());
        }
        Mode::Trace { names, paths } => {
            let resources = Resources::load(&resources)?;
            if (resources.config.width, resources.config.height) != (10, 20) {
                return Err("the bot interface requires a 10 by 20 board".into());
            }
            let bots = [
                named_bot(&names[0], &resources)?,
                named_bot(&names[1], &resources)?,
            ];
            let mut traces = open_traces(&paths)?;
            let mut game = Multiplayer::new(resources);
            game.play_bots(bots, &mut traces)
                .map_err(|err| err.to_string())?;
            print!("{}", game.serialize());
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
