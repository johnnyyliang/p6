use std::{path::Path, process::Command};

fn command() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_p5_tetris"));
    command.current_dir(env!("CARGO_MANIFEST_DIR"));
    command.args(["--resources", "resources"]);
    command
}

macro_rules! fixture {
    ($name:ident, $file:literal) => {
        #[test]
        fn $name() {
            let input = concat!("cli-tests/single-player/", $file, ".txt");
            let output = command()
                .args(["--simulate-inputs-single-player", input])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let expected = std::fs::read(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join(input)
                    .with_extension("expect"),
            )
            .unwrap();
            assert_eq!(
                String::from_utf8(output.stdout).unwrap(),
                String::from_utf8(expected).unwrap()
            );
        }
    };
}

fixture!(gravity, "drop-after-doing-nothing");
fixture!(automatic_lock_and_spawn, "drop-two-after-doing-nothing");
fixture!(hard_drop, "hard-drop");
fixture!(hard_drop_and_move, "hard-drop-right-hard-drop");
fixture!(last_minute_soft_drop, "last-minute-soft-drop");
fixture!(line_clear, "line-clear");
fixture!(left_boundary, "move-left");
fixture!(right_boundary, "move-right");
fixture!(counter_clockwise_rotation, "rotate-counter-clockwise");
fixture!(soft_drop, "soft-drop");
fixture!(temporary_soft_drop, "start-soft-drop-but-stop");
fixture!(top_out, "topped-out");

#[test]
fn missing_input_reports_an_error() {
    let output = command().output().unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("missing --simulate-inputs-single-player")
    );
}

#[test]
fn missing_resources_reports_an_error() {
    let output = command()
        .args([
            "--simulate-inputs-single-player",
            "cli-tests/single-player/hard-drop.txt",
            "--resources",
            "resources/does-not-exist",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("config.json"));
}
