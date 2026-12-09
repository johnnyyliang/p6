use crate::bot::{BadBot, BoardState, GarbageLine, GoodBot, MultiPlayerBot, TetrisAction};
use crate::game::{Action, Game};
use crate::resources::Resources;
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::io::{self, Write};
use std::sync::{Arc, mpsc};
use std::thread;

pub struct Multiplayer {
    pub games: [Game; 2],
    pending: [VecDeque<GarbageLine>; 2],
    delay: usize,
}

fn cancel(queue: &mut VecDeque<GarbageLine>, mut attack: usize) -> usize {
    while attack > 0 {
        let Some(oldest) = queue.front_mut() else {
            break;
        };
        let rows = attack.min(oldest.num_rows_to_create);
        attack -= rows;
        oldest.num_rows_to_create -= rows;
        if oldest.num_rows_to_create == 0 {
            queue.pop_front();
        }
    }
    attack
}

impl Multiplayer {
    pub fn new(resources: impl Into<Arc<Resources>>) -> Self {
        let resources = resources.into();
        Self {
            delay: resources.config.garbage_queue_time,
            games: [Game::new(resources.clone()), Game::new(resources)],
            pending: Default::default(),
        }
    }

    pub fn tick(&mut self, actions: [Action; 2]) {
        let attacks: [usize; 2] = std::array::from_fn(|i| {
            let cleared = self.games[i].tick(actions[i]);
            cancel(&mut self.pending[i], cleared.saturating_sub(1))
        });
        // Both players cancel old garbage before either receives new garbage.
        for (i, rows) in attacks.into_iter().enumerate() {
            if rows > 0 && !self.games[1 - i].is_topped_out() {
                self.pending[1 - i].push_back(GarbageLine {
                    num_rows_to_create: rows,
                    ticks_till_applied: self.delay,
                });
            }
        }
        for (game, queue) in self.games.iter_mut().zip(&mut self.pending) {
            while queue
                .front()
                .is_some_and(|line| line.ticks_till_applied == 0)
            {
                game.apply_garbage(queue.pop_front().unwrap().num_rows_to_create);
            }
            for line in queue {
                line.ticks_till_applied -= 1;
            }
        }
    }

    pub fn bot_action(&mut self, seat: usize, bot: &mut dyn MultiPlayerBot) -> u8 {
        let boards = self.games.each_ref().map(Game::board_state);
        let queues = self.pending.each_mut().map(VecDeque::make_contiguous);
        bot.get_move(
            &boards[seat],
            queues[seat],
            &boards[1 - seat],
            queues[1 - seat],
        )
        .byte()
    }

    pub fn serialize(&self) -> String {
        let [left, right] = self.games.each_ref().map(|game| game.render(false));
        let mut output = String::new();
        for (a, b) in left.lines().zip(right.lines()) {
            writeln!(output, "{a}    {b}").unwrap();
        }
        output
    }
}

pub const BOT_NAMES: [&str; 2] = ["good-bot", "bad-bot"];

pub fn named_bot(
    name: &str,
    resources: &Resources,
) -> Result<Box<dyn MultiPlayerBot + Send>, String> {
    match name {
        "good-bot" => Ok(Box::new(GoodBot::with_resources(resources.clone()))),
        "bad-bot" => Ok(Box::new(BadBot::new())),
        _ => Err(format!("unknown bot: {name}")),
    }
}

struct PlayerView {
    board: BoardState,
    garbage: Vec<GarbageLine>,
}

impl Multiplayer {
    pub fn play_bots(
        &mut self,
        bots: [Box<dyn MultiPlayerBot + Send>; 2],
        traces: &mut [impl Write; 2],
    ) -> io::Result<()> {
        thread::scope(|scope| {
            let [first, second] = bots;
            let clients = [(0, first), (1, second)].map(|(i, mut bot)| {
                let (send_frame, frames) = mpsc::channel::<Arc<[PlayerView; 2]>>();
                let (send_action, actions) = mpsc::channel();
                scope.spawn(move || {
                    for frame in frames {
                        let ours = &frame[i];
                        let theirs = &frame[1 - i];
                        let action = bot.get_move(
                            &ours.board,
                            &ours.garbage,
                            &theirs.board,
                            &theirs.garbage,
                        );
                        if send_action.send(action).is_err() {
                            break;
                        }
                    }
                });
                (send_frame, actions)
            });

            while !self.games.iter().any(Game::is_topped_out) {
                let frame = Arc::new(std::array::from_fn(|i| PlayerView {
                    board: self.games[i].board_state(),
                    garbage: self.pending[i].iter().copied().collect(),
                }));
                for (send, _) in &clients {
                    send.send(Arc::clone(&frame))
                        .map_err(|_| io::Error::other("bot disconnected"))?;
                }
                let mut actions = [TetrisAction::E; 2];
                for (i, (_, recv)) in clients.iter().enumerate() {
                    actions[i] = recv.recv().map_err(io::Error::other)?;
                    traces[i].write_all(&[actions[i].byte()])?;
                }
                self.tick(actions.map(Action::from));
            }
            for trace in traces {
                trace.flush()?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::CellState;

    fn attacking_trace() -> impl Iterator<Item = Action> {
        include_str!("../cli-tests/multi-player/basic.txt")
            .split_ascii_whitespace()
            .nth(1)
            .unwrap()
            .bytes()
            .map(|byte| Action::try_from(byte).unwrap())
    }

    #[test]
    fn simultaneous_attacks_with_zero_delay_both_land() {
        let mut data = Resources::bundled();
        data.config.garbage_queue_time = 0;
        let mut game = Multiplayer::new(data);
        for action in attacking_trace().take(49) {
            game.tick([action; 2]);
        }
        for player in &game.games {
            let bottom = player.board_state().board[0];
            assert_eq!(bottom[7], CellState::Empty);
            assert_eq!(
                bottom.iter().filter(|&&c| c == CellState::Filled).count(),
                9
            );
        }
        assert!(game.pending.iter().all(VecDeque::is_empty));
    }

    #[test]
    fn a_triple_cancels_oldest_rows_before_timers_expire() {
        let mut game = Multiplayer::new(Resources::bundled());
        let mut trace = attacking_trace();
        for action in trace.by_ref().take(77) {
            game.tick([Action::Wait, action]);
        }
        let line = |rows, ticks| GarbageLine {
            num_rows_to_create: rows,
            ticks_till_applied: ticks,
        };
        game.pending[1] = [line(1, 0), line(2, 1)].into();
        game.tick([Action::Wait, trace.next().unwrap()]);
        assert!(game.pending[0].is_empty());
        assert_eq!(game.pending[1], [line(1, 0)]);
        game.tick([Action::Wait; 2]);
        assert!(game.pending[1].is_empty());
        assert_eq!(game.games[1].board_state().board[0][7], CellState::Empty);
    }
}
