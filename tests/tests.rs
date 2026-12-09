use p5_tetris::bot::{
    BoardState, Bot, CellState, GoodBot, MultiPlayerBot, PlacementBot, TetrominoType,
};
use p5_tetris::game::{Action, Game};
use p5_tetris::multiplayer::{Multiplayer, named_bot};
use p5_tetris::resources::Resources;
use std::path::Path;

pub type MySinglePlayerBot = PlacementBot;
pub type MyMultiPlayerBot = GoodBot;

fn resources() -> Resources {
    Resources::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("resources")).unwrap()
}

fn empty_state() -> BoardState {
    BoardState {
        tetromino_row: 20,
        tetromino_col: 4,
        tetromino_rotation: 0,
        tetromino: TetrominoType::J,
        board: [[CellState::Empty; 10]; 20],
    }
}

#[test]
fn create_bot_and_get_any_action_test() {
    let _ = MySinglePlayerBot::new().get_move(&empty_state());
}

#[test]
fn create_mut_bot_and_get_any_action_test() {
    let state = empty_state();
    let _ = MyMultiPlayerBot::new().get_move(&state, &[], &state, &[]);
}

#[test]
fn single_player_bot_clears_forty_lines() {
    let mut bot = MySinglePlayerBot::new();
    let mut game = Game::new(resources());
    let mut lines = 0;
    for _ in 0..5000 {
        let action = bot.get_move(&game.board_state());
        lines += game.tick(action.into());
        assert!(!game.is_topped_out(), "topped out after {lines} lines");
        if lines >= 40 {
            return;
        }
    }
    panic!("only cleared {lines} lines in 5000 frames");
}

fn replay(inputs: [&[u8]; 2]) -> Multiplayer {
    let mut game = Multiplayer::new(resources());
    assert_eq!(inputs[0].len(), inputs[1].len());
    for (&a, &b) in inputs[0].iter().zip(inputs[1]) {
        game.tick([a, b].map(|byte| Action::try_from(byte).unwrap()));
    }
    game
}

#[test]
fn multiplayer_garbage_fixture() {
    let mut inputs = include_str!("../cli-tests/multi-player/basic.txt").split_ascii_whitespace();
    let game = replay([
        inputs.next().unwrap().as_bytes(),
        inputs.next().unwrap().as_bytes(),
    ]);
    assert_eq!(
        game.serialize(),
        include_str!("../cli-tests/multi-player/basic.expect")
    );
}

#[test]
fn good_bot_wins_in_either_seat_and_traces_replay() {
    for good in 0..2 {
        let data = resources();
        let bots = std::array::from_fn(|i| {
            named_bot(if i == good { "good-bot" } else { "bad-bot" }, &data).unwrap()
        });
        let mut game = Multiplayer::new(data);
        let mut traces = [Vec::new(), Vec::new()];
        game.play_bots(bots, &mut traces).unwrap();
        assert!(!game.games[good].is_topped_out());
        assert!(game.games[1 - good].is_topped_out());
        let replayed = replay([&traces[0], &traces[1]]);
        for i in 0..2 {
            assert_eq!(game.games[i].serialize(), replayed.games[i].serialize());
        }
    }
}
