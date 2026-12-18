//! `holosmith container fake-pi`, measured as a process (spec item 10 step 2).
//!
//! The smoke run needs a container's `pi` that the candidate's own bytes can be, and the honest place to measure it is
//! a real process over real pipes: `CARGO_BIN_EXE_holosmith` is the file `cargo test` compiled, so there is no daemon,
//! no image and no network in any of these.
//!
//! **One behaviour: a program on a terminal.** The fake draws one line and exits 0, which is what a session's helper
//! runs in a promotion (ADR-0137), and what the smoke image's wrapper asks for with
//! [`holosmith_cli::fake_pi::TERMINAL_FLAG`]. A program that decided by looking at its own stdout would be a fake that
//! behaves differently in a gate than in production, so nothing here asks the kernel.

use std::process::Command;

/// The image's `pi` answers the pinned version, which is what keeps `agent::version_check` measured in a smoke run.
#[test]
fn version_is_the_pinned_one() {
    let output = Command::new(env!("CARGO_BIN_EXE_holosmith"))
        .args(["container", "fake-pi", "--version"])
        .output()
        .expect("the binary runs");
    assert!(output.status.success(), "the fake refused --version");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        holosmith_cli::pins::pi_version(),
        "the image's pi must answer the pin, or the launch records a version the binary is not built for"
    );
}

/// The terminal behaviour: one line drawn with a real screen sequence, and a clean exit.
///
/// This is the shape a session's container runs (ADR-0137), so it is measured at the process level: the bytes a
/// promotion's `session.log` asserts are these, and the status is what the exit classifier reads as `pi_exit`.
#[test]
fn the_terminal_flag_draws_one_line_and_exits_cleanly() {
    let output = Command::new(env!("CARGO_BIN_EXE_holosmith"))
        .args([
            "container",
            "fake-pi",
            holosmith_cli::fake_pi::TERMINAL_FLAG,
            "--approve",
            "--continue",
            "--model",
            "claude-sonnet-4.5",
            "--thinking",
            "high",
        ])
        .output()
        .expect("the binary runs");
    assert!(output.status.success(), "the fake refused the terminal");
    let drawn = String::from_utf8(output.stdout).expect("the drawing is UTF-8");
    assert!(
        drawn.contains(holosmith_cli::fake_pi::TERMINAL_LINE),
        "the terminal's line is not what was drawn: {drawn:?}"
    );
    assert!(
        drawn.contains('\u{1b}'),
        "a program on a terminal draws sequences, not just text: {drawn:?}"
    );
    assert_eq!(
        output.stderr.len(),
        0,
        "the fake said something on stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}
