//! `holosmith container fake-pi`, measured as a process (spec item 10 step 2).
//!
//! The smoke run needs a container's `pi` that the candidate's own bytes can be, and the honest place to measure it is
//! a real process over real pipes: `CARGO_BIN_EXE_holosmith` is the file `cargo test` compiled, so there is no daemon,
//! no image and no network in any of these.
//!
//! **One behaviour: a program on a terminal.** The fake draws one line and exits 0, which is what a session's helper
//! runs in a promotion (ADR-0137), and what the smoke image's wrapper asks for with
//! [`holosmith::fake_pi::TERMINAL_FLAG`]. A program that decided by looking at its own stdout would be a fake that
//! behaves differently in a gate than in production, so nothing here asks the kernel.

use std::path::Path;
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
        holosmith::pins::pi_version(),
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
            holosmith::fake_pi::TERMINAL_FLAG,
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
        drawn.contains(holosmith::fake_pi::TERMINAL_LINE),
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

/// The smoke script and this binary agree about the three strings both of them spell: the line the fake draws, the
/// reason a clean exit carries and the file a session's terminal is kept in.
///
/// The promotion's candidate check is `scripts/smoke.sh` (ADR-0148), so the sentence one side writes and the other
/// asserts now live in two files. This is what holds them to one spelling instead of two that happen to match today:
/// a renamed constant fails here rather than turning a promotion red with a sentence about a log that does not have
/// the drawing in it.
#[test]
fn the_smoke_script_spells_the_fakes_line_the_exit_reason_and_the_log_file() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/smoke.sh");
    let text = std::fs::read_to_string(&script).expect("scripts/smoke.sh is readable");
    assert!(
        text.contains(holosmith::fake_pi::TERMINAL_LINE),
        "{script:?} does not carry the fake's terminal line"
    );
    assert!(
        text.contains(&format!("PI_EXIT={}", holosmith::exit::PI_EXIT)),
        "{script:?} does not spell the clean exit's reason as this binary does"
    );
    assert!(
        text.contains(&format!("LOG_FILE={}", holosmith::exit::LOG_FILE)),
        "{script:?} does not name the session's log file as this binary does"
    );
}
