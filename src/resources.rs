use serde::Deserialize;
use std::{collections::HashMap, fs, path::Path};

pub type Offset = [i32; 2];

#[derive(Clone, Deserialize)]
pub struct Config {
    pub width: usize,
    pub height: usize,
    pub gravity: u64,
    pub gravity_decrease: u64,
    pub lock_delay: u64,
    pub random_seed: [u8; 16],
    #[serde(default)]
    pub garbage_queue_time: usize,
}

#[derive(Clone, Deserialize)]
pub struct Tetromino {
    pub states: [[Offset; 4]; 4],
    pub wall_kick: String,
}

impl Tetromino {
    pub(crate) fn cells(&self, [x, y]: Offset, rotation: usize) -> [Offset; 4] {
        self.states[rotation].map(|[dx, dy]| [x + dx, y + dy])
    }
}

#[derive(Clone, Deserialize)]
pub struct WallKicks {
    o: Vec<Offset>,
    r: Vec<Offset>,
    t: Vec<Offset>,
    l: Vec<Offset>,
}

impl WallKicks {
    pub fn state(&self, rotation: usize) -> &[Offset] {
        [&self.o, &self.r, &self.t, &self.l][rotation]
    }

    pub(crate) fn rotate(
        &self,
        [x, y]: Offset,
        from: usize,
        to: usize,
        fits: impl Fn(Offset) -> bool,
    ) -> Option<Offset> {
        self.state(from)
            .iter()
            .zip(self.state(to))
            .map(|(a, b)| [x + a[0] - b[0], y + a[1] - b[1]])
            .find(|&position| fits(position))
    }
}

#[derive(Clone)]
pub struct Resources {
    pub config: Config,
    pub tetrominoes: Vec<Tetromino>,
    pub wall_kicks: HashMap<String, WallKicks>,
}

impl Resources {
    pub fn load(directory: &Path) -> Result<Self, String> {
        fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
            let data = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
            serde_json::from_slice(&data).map_err(|error| format!("{}: {error}", path.display()))
        }

        Self::from_parts(
            read(&directory.join("config.json"))?,
            read(&directory.join("tetrominoes.json"))?,
            read(&directory.join("wall_kicks.json"))?,
        )
    }

    pub(crate) fn bundled() -> Self {
        Self::from_parts(
            serde_json::from_str(include_str!("../resources/config.json")).unwrap(),
            serde_json::from_str(include_str!("../resources/tetrominoes.json")).unwrap(),
            serde_json::from_str(include_str!("../resources/wall_kicks.json")).unwrap(),
        )
        .expect("invalid bundled Tetris resources")
    }

    fn from_parts(
        config: Config,
        mut shapes: HashMap<String, Tetromino>,
        wall_kicks: HashMap<String, WallKicks>,
    ) -> Result<Self, String> {
        if config.width == 0
            || config.width > i32::MAX as usize
            || config.height == 0
            || config.height > (i32::MAX - 2) as usize
        {
            return Err("board dimensions must be positive and fit in signed coordinates".into());
        }
        let tetrominoes = ["i", "j", "l", "o", "s", "t", "z"]
            .into_iter()
            .map(|name| {
                shapes
                    .remove(name)
                    .ok_or_else(|| format!("missing tetromino {name}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        for piece in &tetrominoes {
            let kicks = wall_kicks
                .get(&piece.wall_kick)
                .ok_or_else(|| format!("missing wall kicks {}", piece.wall_kick))?;
            let count = kicks.state(0).len();
            if count == 0 || (1..4).any(|rotation| kicks.state(rotation).len() != count) {
                return Err(format!("inconsistent wall kicks {}", piece.wall_kick));
            }
        }
        Ok(Self {
            config,
            tetrominoes,
            wall_kicks,
        })
    }
}
