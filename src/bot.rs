use crate::resources::{Offset, Resources, Tetromino};
use std::{cmp::Ordering, thread};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TetrominoType {
    I,
    J,
    L,
    O,
    S,
    Z,
    T,
}

impl TetrominoType {
    pub(crate) const BAG_ORDER: [Self; 7] = [
        Self::I,
        Self::J,
        Self::L,
        Self::O,
        Self::S,
        Self::T,
        Self::Z,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TetrisAction {
    C,
    W,
    L,
    R,
    D,
    H,
    E,
}

impl TetrisAction {
    pub(crate) fn byte(self) -> u8 {
        b"CWLRDHE"[self as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellState {
    Filled,
    Empty,
}

#[derive(Clone)]
pub struct BoardState {
    pub tetromino_row: usize,
    pub tetromino_col: usize,
    pub tetromino_rotation: usize,
    pub tetromino: TetrominoType,
    pub board: [[CellState; 10]; 20],
}

pub trait SinglePlayerBot {
    fn new() -> Self;
    fn get_move(&mut self, board_state: &BoardState) -> TetrisAction;
}

pub use SinglePlayerBot as Bot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GarbageLine {
    pub num_rows_to_create: usize,
    pub ticks_till_applied: usize,
}

pub trait MultiPlayerBot {
    fn new() -> Self
    where
        Self: Sized;
    fn get_move(
        &mut self,
        p1_state: &BoardState,
        p1_garbage: &[GarbageLine],
        p2_state: &BoardState,
        p2_garbage: &[GarbageLine],
    ) -> TetrisAction;
}

impl BoardState {
    fn fits(&self, piece: &Tetromino, position: Offset, rotation: usize) -> bool {
        piece.cells(position, rotation).into_iter().all(|[x, y]| {
            (0..10).contains(&x)
                && y >= 0
                && (y >= 20 || self.board[y as usize][x as usize] == CellState::Empty)
        })
    }
}

fn landing_cost(mut board: [[CellState; 10]; 20], cells: [Offset; 4]) -> Option<i32> {
    for [x, y] in cells {
        *board.get_mut(y as usize)?.get_mut(x as usize)? = CellState::Filled;
    }
    let mut heights = [0i32; 10];
    let mut holes = 0;
    let mut clears = 0;
    for row in board.iter().rev() {
        if row.iter().all(|&cell| cell == CellState::Filled) {
            clears += 1;
            continue;
        }
        for (height, cell) in heights.iter_mut().zip(row) {
            if *cell == CellState::Filled {
                *height += 1;
            } else if *height > 0 {
                *height += 1;
                holes += 1;
            }
        }
    }
    let bumpiness: i32 = heights.windows(2).map(|h| (h[0] - h[1]).abs()).sum();
    let peak = heights.iter().max().unwrap();
    Some(
        20 * holes + 2 * heights.iter().sum::<i32>() + 4 * peak + 3 * bumpiness
            - 6 * clears * clears,
    )
}

struct Choice {
    cost: i32,
    steps: usize,
    first: TetrisAction,
}

impl Choice {
    fn rank(&self) -> (i32, usize) {
        (self.cost, self.steps)
    }
}

pub struct PlacementBot {
    resources: Resources,
}

impl PlacementBot {
    fn best_in_rotation(
        &self,
        state: &BoardState,
        piece: &Tetromino,
        turns: usize,
    ) -> Option<Choice> {
        let mut position = [state.tetromino_col as i32, state.tetromino_row as i32];
        let mut rotation = state.tetromino_rotation;
        let kicks = &self.resources.wall_kicks[&piece.wall_kick];
        let turn_count = turns.min(4 - turns);
        for _ in 0..turn_count {
            let next = (rotation + if turns == 3 { 3 } else { 1 }) % 4;
            position =
                kicks.rotate(position, rotation, next, |pos| state.fits(piece, pos, next))?;
            rotation = next;
        }

        let [pivot, row] = position;
        let mut left = pivot;
        while state.fits(piece, [left - 1, row], rotation) {
            left -= 1;
        }
        let mut best: Option<Choice> = None;
        for col in left..10 {
            if !state.fits(piece, [col, row], rotation) {
                break;
            }
            let mut bottom = row;
            while state.fits(piece, [col, bottom - 1], rotation) {
                bottom -= 1;
            }
            let Some(cost) = landing_cost(state.board, piece.cells([col, bottom], rotation)) else {
                continue;
            };
            let first = match turns {
                3 => TetrisAction::W,
                1 | 2 => TetrisAction::C,
                _ => match col.cmp(&pivot) {
                    Ordering::Less => TetrisAction::L,
                    Ordering::Greater => TetrisAction::R,
                    Ordering::Equal => TetrisAction::H,
                },
            };
            let choice = Choice {
                cost,
                steps: turn_count + pivot.abs_diff(col) as usize,
                first,
            };
            if best
                .as_ref()
                .is_none_or(|previous| choice.rank() < previous.rank())
            {
                best = Some(choice);
            }
        }
        best
    }

    fn choose(&self, state: &BoardState, parallel: bool) -> TetrisAction {
        let index = TetrominoType::BAG_ORDER
            .iter()
            .position(|&t| t == state.tetromino)
            .unwrap();
        let piece = &self.resources.tetrominoes[index];
        let search = |rotations: std::ops::Range<usize>| {
            rotations
                .filter_map(|turns| self.best_in_rotation(state, piece, turns))
                .min_by_key(Choice::rank)
        };
        let best = if parallel {
            thread::scope(|scope| {
                let worker = scope.spawn(|| search(2..4));
                [search(0..2), worker.join().unwrap()]
                    .into_iter()
                    .flatten()
                    .min_by_key(Choice::rank)
            })
        } else {
            search(0..4)
        };
        best.map_or(TetrisAction::H, |choice| choice.first)
    }
}

impl SinglePlayerBot for PlacementBot {
    fn new() -> Self {
        Self {
            resources: Resources::bundled(),
        }
    }

    fn get_move(&mut self, state: &BoardState) -> TetrisAction {
        self.choose(state, true)
    }
}

pub struct GoodBot(PlacementBot);

impl GoodBot {
    pub(crate) fn with_resources(resources: Resources) -> Self {
        Self(PlacementBot { resources })
    }
}

impl MultiPlayerBot for GoodBot {
    fn new() -> Self {
        Self(PlacementBot::new())
    }

    fn get_move(
        &mut self,
        ours: &BoardState,
        _: &[GarbageLine],
        _: &BoardState,
        _: &[GarbageLine],
    ) -> TetrisAction {
        self.0.choose(ours, false)
    }
}

pub struct BadBot;

impl MultiPlayerBot for BadBot {
    fn new() -> Self {
        Self
    }

    fn get_move(
        &mut self,
        _: &BoardState,
        _: &[GarbageLine],
        _: &BoardState,
        _: &[GarbageLine],
    ) -> TetrisAction {
        TetrisAction::H
    }
}
