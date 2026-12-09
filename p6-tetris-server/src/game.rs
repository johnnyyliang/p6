use crate::bot::{BoardState, CellState, TetrisAction, TetrominoType};
use crate::resources::{Offset, Resources};
use rand::{Rng, SeedableRng, seq::SliceRandom};
use rand_xoshiro::Xoshiro128PlusPlus;
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
pub enum Action {
    Clockwise,
    CounterClockwise,
    Left,
    Right,
    SoftDrop,
    HardDrop,
    Wait,
}

impl TryFrom<u8> for Action {
    type Error = String;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            b'C' => Ok(Self::Clockwise),
            b'W' => Ok(Self::CounterClockwise),
            b'L' => Ok(Self::Left),
            b'R' => Ok(Self::Right),
            b'D' => Ok(Self::SoftDrop),
            b'H' => Ok(Self::HardDrop),
            b'E' => Ok(Self::Wait),
            _ => Err(format!("invalid input byte {value:#04x}")),
        }
    }
}

impl From<TetrisAction> for Action {
    fn from(action: TetrisAction) -> Self {
        match action {
            TetrisAction::C => Self::Clockwise,
            TetrisAction::W => Self::CounterClockwise,
            TetrisAction::L => Self::Left,
            TetrisAction::R => Self::Right,
            TetrisAction::D => Self::SoftDrop,
            TetrisAction::H => Self::HardDrop,
            TetrisAction::E => Self::Wait,
        }
    }
}

struct BagRandomizer {
    bag: [usize; 7],
    index: usize,
    rng: Xoshiro128PlusPlus,
}

impl BagRandomizer {
    fn new(seed: [u8; 16]) -> Self {
        let mut rng = Xoshiro128PlusPlus::from_seed(seed);
        let mut bag = [0, 1, 2, 3, 4, 5, 6];
        bag.shuffle(&mut rng);
        Self { bag, index: 0, rng }
    }

    fn next(&mut self) {
        self.index += 1;
        if self.index == self.bag.len() {
            self.bag.shuffle(&mut self.rng);
            self.index = 0;
        }
    }
}

pub struct Game {
    resources: Arc<Resources>,
    board: Vec<Vec<bool>>,
    bag: BagRandomizer,
    garbage_rng: Xoshiro128PlusPlus,
    position: Offset,
    rotation: usize,
    frames_since_fall: u64,
    topped_out: bool,
}

impl Game {
    pub fn new(resources: impl Into<Arc<Resources>>) -> Self {
        let resources = resources.into();
        let config = &resources.config;
        Self {
            board: vec![vec![false; config.width]; config.height + 2],
            bag: BagRandomizer::new(config.random_seed),
            garbage_rng: Xoshiro128PlusPlus::from_seed(config.random_seed),
            position: [((config.width - 1) / 2) as i32, config.height as i32],
            rotation: 0,
            frames_since_fall: 0,
            topped_out: false,
            resources,
        }
    }

    fn cells(&self, position: Offset, rotation: usize) -> [Offset; 4] {
        self.resources.tetrominoes[self.bag.bag[self.bag.index]].cells(position, rotation)
    }

    fn fits(&self, position: Offset, rotation: usize) -> bool {
        self.cells(position, rotation).iter().all(|&[x, y]| {
            x >= 0 && x < self.resources.config.width as i32 && y >= 0 && !self.occupied(x, y)
        })
    }

    fn occupied(&self, x: i32, y: i32) -> bool {
        self.board
            .get(y as usize)
            .and_then(|row| row.get(x as usize))
            == Some(&true)
    }

    fn translate(&mut self, dx: i32, dy: i32) -> bool {
        let position = [self.position[0] + dx, self.position[1] + dy];
        if self.fits(position, self.rotation) {
            self.position = position;
            true
        } else {
            false
        }
    }

    fn rotate(&mut self, clockwise: bool) {
        let rotation = (self.rotation + if clockwise { 1 } else { 3 }) % 4;
        let piece = &self.resources.tetrominoes[self.bag.bag[self.bag.index]];
        let kicks = &self.resources.wall_kicks[&piece.wall_kick];
        if let Some(position) = kicks.rotate(self.position, self.rotation, rotation, |position| {
            self.fits(position, rotation)
        }) {
            self.position = position;
            self.rotation = rotation;
        }
    }

    fn lock(&mut self) -> usize {
        for [x, y] in self.cells(self.position, self.rotation) {
            // Hidden spawn rows remain visible after a partial lock out.
            if y >= self.resources.config.height as i32 {
                self.topped_out = true;
            }
            if let Some(row) = self.board.get_mut(y as usize)
                && let Some(cell) = row.get_mut(x as usize)
            {
                *cell = true;
            }
        }
        if self.topped_out {
            return 0;
        }
        let before = self.board.len();
        self.board.retain(|row| !row.iter().all(|&cell| cell));
        let cleared = before - self.board.len();
        self.board.resize(
            self.resources.config.height + 2,
            vec![false; self.resources.config.width],
        );
        self.bag.next();
        self.position = [
            ((self.resources.config.width - 1) / 2) as i32,
            self.resources.config.height as i32,
        ];
        self.rotation = 0;
        self.frames_since_fall = 0;
        cleared
    }

    pub fn tick(&mut self, action: Action) -> usize {
        if self.topped_out {
            return 0;
        }
        match action {
            Action::Clockwise => self.rotate(true),
            Action::CounterClockwise => self.rotate(false),
            Action::Left => {
                self.translate(-1, 0);
            }
            Action::Right => {
                self.translate(1, 0);
            }
            Action::HardDrop => {
                while self.translate(0, -1) {}
                return self.lock();
            }
            Action::SoftDrop | Action::Wait => {}
        }

        self.frames_since_fall = self.frames_since_fall.saturating_add(1);
        let config = &self.resources.config;
        let gravity = if matches!(action, Action::SoftDrop) {
            config.gravity.saturating_sub(config.gravity_decrease)
        } else {
            config.gravity
        };
        if self.fits([self.position[0], self.position[1] - 1], self.rotation) {
            if self.frames_since_fall >= gravity {
                self.translate(0, -1);
                self.frames_since_fall = 0;
            }
        } else if self.frames_since_fall >= config.lock_delay {
            return self.lock();
        }
        0
    }

    pub fn is_topped_out(&self) -> bool {
        self.topped_out
    }

    pub fn board_state(&self) -> BoardState {
        let mut board = [[CellState::Empty; 10]; 20];
        for (dest, row) in board.iter_mut().zip(&self.board) {
            for (cell, &filled) in dest.iter_mut().zip(row) {
                if filled {
                    *cell = CellState::Filled;
                }
            }
        }
        BoardState {
            tetromino_row: self.position[1] as usize,
            tetromino_col: self.position[0] as usize,
            tetromino_rotation: self.rotation,
            tetromino: TetrominoType::BAG_ORDER[self.bag.bag[self.bag.index]],
            board,
        }
    }

    pub(crate) fn apply_garbage(&mut self, count: usize) {
        if self.topped_out || count == 0 {
            return;
        }
        let config = &self.resources.config;
        let hole = self.garbage_rng.next_u32() as usize % config.width;
        let first_lost = config.height.saturating_sub(count);
        self.topped_out = self.board[first_lost..].iter().flatten().any(|&cell| cell)
            || (count > config.height && config.width > 1);
        let count = count.min(self.board.len());
        self.board.rotate_right(count);
        for row in &mut self.board[..count] {
            row.fill(true);
            row[hole] = false;
        }
        // A rising stack can reach a falling piece before it locks.
        while !self.topped_out
            && self
                .cells(self.position, self.rotation)
                .iter()
                .any(|&[x, y]| self.occupied(x, y))
        {
            self.position[1] += 1;
        }
    }

    pub fn serialize(&self) -> String {
        self.render(true)
    }

    pub(crate) fn render(&self, include_empty_spawn_rows: bool) -> String {
        let mut board = self.board.clone();
        if !self.topped_out {
            for [x, y] in self.cells(self.position, self.rotation) {
                if let Some(row) = board.get_mut(y as usize)
                    && let Some(cell) = row.get_mut(x as usize)
                {
                    *cell = true;
                }
            }
        }
        if !include_empty_spawn_rows {
            while board.len() > self.resources.config.height
                && board.last().unwrap().iter().all(|&cell| !cell)
            {
                board.pop();
            }
        }
        let mut output = String::new();
        for row in board.iter().rev() {
            for &cell in row {
                output.push(if cell { 'o' } else { '.' });
            }
            output.push('\n');
        }
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn game() -> Game {
        Game::new(
            Resources::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("resources")).unwrap(),
        )
    }

    #[test]
    fn each_bag_contains_every_piece() {
        let mut bag = BagRandomizer::new([4; 16]);
        for _ in 0..20 {
            let mut pieces = Vec::new();
            for _ in 0..7 {
                pieces.push(bag.bag[bag.index]);
                bag.next();
            }
            pieces.sort();
            assert_eq!(pieces, (0..7).collect::<Vec<_>>());
        }
    }

    #[test]
    fn lock_delay_starts_after_the_last_fall() {
        let mut game = game();
        for _ in 0..400 {
            game.tick(Action::Wait);
        }
        assert_eq!(game.position[1], 0);
        assert!(game.board.iter().flatten().all(|&cell| !cell));
        for _ in 0..14 {
            game.tick(Action::Wait);
        }
        assert!(game.board.iter().flatten().all(|&cell| !cell));
        game.tick(Action::Wait);
        assert_eq!(game.board.iter().flatten().filter(|&&cell| cell).count(), 4);
        assert_eq!(game.position[1], 20);
        assert_eq!(game.frames_since_fall, 0);
    }

    #[test]
    fn normal_piece_kicks_up_from_the_floor() {
        let mut game = game();
        game.bag.bag[0] = 5; // T
        game.position = [4, 0];
        game.rotate(true);
        assert_eq!(game.rotation, 1);
        assert_eq!(game.position, [3, 1]);
        assert!(game.fits(game.position, game.rotation));
    }

    #[test]
    fn i_piece_kicks_away_from_the_wall() {
        let mut game = game();
        game.bag.bag[0] = 0;
        game.rotation = 1;
        game.position = [0, 5];
        game.rotate(false);
        assert_eq!(game.rotation, 0);
        assert_eq!(game.position, [1, 5]);
        assert!(game.fits(game.position, game.rotation));
    }

    #[test]
    fn square_rotation_preserves_occupied_cells() {
        let mut game = game();
        game.bag.bag[0] = 3;
        let mut original = game.cells(game.position, game.rotation);
        original.sort();
        for _ in 0..4 {
            game.rotate(true);
            let mut cells = game.cells(game.position, game.rotation);
            cells.sort();
            assert_eq!(cells, original);
        }
    }

    #[test]
    fn blocked_rotation_leaves_piece_unchanged() {
        let mut game = game();
        game.bag.bag[0] = 5;
        game.position = [4, 5];
        game.board.iter_mut().for_each(|row| row.fill(true));
        for [x, y] in game.cells(game.position, game.rotation) {
            game.board[y as usize][x as usize] = false;
        }
        game.rotate(true);
        assert_eq!(game.rotation, 0);
        assert_eq!(game.position, [4, 5]);
    }

    #[test]
    fn partial_lock_out_precedes_line_clearing() {
        let mut game = game();
        game.bag.bag[0] = 3;
        game.position = [4, 19];
        game.board[19].fill(true);
        game.lock();
        assert!(game.is_topped_out());
        assert!(game.board[19].iter().all(|&cell| cell));
        let output = game.serialize();
        game.tick(Action::HardDrop);
        assert_eq!(game.serialize(), output);
    }

    #[test]
    fn garbage_can_top_out_a_board_and_freezes_it() {
        let mut game = game();
        game.board[18][4] = true;
        game.apply_garbage(2);
        assert!(game.is_topped_out());
        assert!(game.board[20][4]);
        assert_eq!(game.board[0], game.board[1]);
        assert!(!game.board[0][7]);
        let board = game.serialize();
        game.apply_garbage(3);
        game.tick(Action::HardDrop);
        assert_eq!(game.serialize(), board);
    }
}
