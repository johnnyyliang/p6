use super::session::Outcome;
use p6_tetris_server::protocol::invalid;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fmt::Write as _,
    fs::{File, OpenOptions},
    io::{self, BufRead, BufReader, Write},
    path::Path,
};

#[derive(Serialize, Deserialize)]
enum Change {
    Register(String),
    Game([String; 2], Outcome),
}

struct Rating {
    elo: i32,
    wins: u64,
    losses: u64,
    draws: u64,
}

pub fn expected(a: i32, b: i32) -> f64 {
    1.0 / (1.0 + 10_f64.powf(f64::from(b - a) / 400.0))
}

pub struct Ratings {
    bots: HashMap<String, Rating>,
    journal: File,
}

impl Ratings {
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(path)?;
        file.try_lock().map_err(io::Error::other)?;
        let mut reader = BufReader::new(file.try_clone()?);
        let mut ratings = Self {
            journal: file,
            bots: HashMap::new(),
        };
        let mut end = 0;
        let mut line = Vec::new();
        while reader.read_until(b'\n', &mut line)? > 0 {
            if line.last() != Some(&b'\n') {
                ratings.journal.set_len(end)?;
                break;
            }
            ratings.apply(serde_json::from_slice(&line)?)?;
            end += line.len() as u64;
            line.clear();
        }
        Ok(ratings)
    }

    fn apply(&mut self, change: Change) -> io::Result<()> {
        match change {
            Change::Register(name) => {
                if self
                    .bots
                    .insert(
                        name,
                        Rating {
                            elo: 1000,
                            wins: 0,
                            losses: 0,
                            draws: 0,
                        },
                    )
                    .is_some()
                {
                    return Err(invalid("duplicate registration in leaderboard journal"));
                }
            }
            Change::Game(names, outcome) => {
                let [Some(a), Some(b)] = self.bots.get_disjoint_mut([&names[0], &names[1]]) else {
                    return Err(invalid("unknown player in leaderboard journal"));
                };
                let delta = (32.0 * (outcome.score() - expected(a.elo, b.elo))).round() as i32;
                a.elo += delta;
                b.elo -= delta;
                match outcome {
                    Outcome::First => {
                        a.wins += 1;
                        b.losses += 1;
                    }
                    Outcome::Second => {
                        b.wins += 1;
                        a.losses += 1;
                    }
                    Outcome::Draw => {
                        a.draws += 1;
                        b.draws += 1;
                    }
                }
            }
        }
        Ok(())
    }

    fn commit(&mut self, change: Change) -> io::Result<()> {
        let mut record = serde_json::to_vec(&change)?;
        record.push(b'\n');
        self.journal.write_all(&record)?;
        self.apply(change)
    }

    pub fn register(&mut self, name: &str) -> io::Result<bool> {
        if self.bots.contains_key(name) {
            return Ok(false);
        }
        self.commit(Change::Register(name.to_owned()))?;
        Ok(true)
    }

    pub fn finish(&mut self, names: [String; 2], outcome: Outcome) -> io::Result<()> {
        self.commit(Change::Game(names, outcome))
    }

    pub fn elo(&self, name: &str) -> Option<i32> {
        self.bots.get(name).map(|bot| bot.elo)
    }

    pub fn leaderboard(&self) -> String {
        let mut rows: Vec<_> = self.bots.iter().collect();
        rows.sort_unstable_by(|(na, a), (nb, b)| b.elo.cmp(&a.elo).then(na.cmp(nb)));
        let mut text = format!("LEADERBOARD {}\n", rows.len());
        for (i, (name, r)) in rows.into_iter().enumerate() {
            writeln!(
                text,
                "{} {name} {} {} {} {}",
                i + 1,
                r.elo,
                r.wins,
                r.losses,
                r.draws
            )
            .unwrap();
        }
        text
    }
}
