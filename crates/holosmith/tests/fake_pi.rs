//! `holosmith container fake-pi`, measured as a process (spec item 10 step 2).
//!
//! The smoke run needs a container's `pi` that the candidate's own bytes can be, and the honest place to measure it is
//! a real process over real pipes: `CARGO_BIN_EXE_holosmith` is the file `cargo test` compiled, so there is no daemon,
//! no image and no network in any of these.
//!
//! **Two behaviours, and the flag says which.** Without [`holosmith::fake_pi::TERMINAL_FLAG`] the fake is the RPC peer
//! that replays a recorded turn — which is what the frames the transcript used to publish are still measured from, and
//! what `scripts/verify.sh`'s `case_smoke` drives over two pipes. With it, the fake is a program on a terminal: it
//! draws one line and exits 0, which is what a session's helper runs in a promotion (ADR-0137). A program that decided
//! by looking at its own stdout would be a fake that behaves differently in a gate than in production, so nothing here
//! asks the kernel.

use std::process::Command;

use holosmith::rpc::{Mapped, Mapping};
use serde_json::Value;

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

/// The frames the shipped mapping makes of the replayed records: a delta and a tool pair with one id.
///
/// This is the arm the acceptance names — "including deltas and a tool call" — put through
/// [`holosmith::rpc::Mapping`], the same function `pump` uses in a served turn. It is the one test here that would
/// catch a replay whose records were well-formed but out of the order the mapping needs.
#[test]
fn the_replayed_records_map_to_a_delta_and_a_tool_pair() {
    let output = Command::new(env!("CARGO_BIN_EXE_holosmith"))
        .args(["container", "fake-pi"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("the binary runs");
    {
        use std::io::Write as _;
        output
            .stdin
            .as_ref()
            .expect("a piped stdin")
            .write_all(b"{\"id\":\"t-1\",\"type\":\"prompt\",\"message\":\"hi\"}\n")
            .expect("the command is written");
    }
    let output = output.wait_with_output().expect("the fake exits");
    assert!(output.status.success(), "the fake refused the prompt");
    let stdout = String::from_utf8(output.stdout).expect("the replay writes UTF-8");

    let mut mapping = Mapping::new("0123456789abcdef");
    let mut frames: Vec<(String, Value)> = Vec::new();
    let mut settled = false;
    for line in stdout.lines() {
        let record: Value = serde_json::from_str(line).expect("every line is a record");
        match mapping.map(&record) {
            Mapped::Frame { kind, payload } => frames.push((
                kind.to_string(),
                serde_json::from_str(&payload).expect("a frame's payload is JSON"),
            )),
            Mapped::Settled { aborted } => {
                assert!(!aborted, "the replay was not aborted");
                settled = true;
            }
            // A tool's result with no data root: the mapping answers the frame's previewed shape, which is what this
            // test needs (the storage half is `tests/rpc.rs`'s).
            other => {
                if let Some((kind, payload)) = other.into_frame() {
                    frames.push((
                        kind.to_string(),
                        serde_json::from_str(&payload).expect("a frame's payload is JSON"),
                    ));
                }
            }
        }
    }
    assert!(settled, "the mapping never saw `agent_settled`");

    let kinds: Vec<&str> = frames.iter().map(|(kind, _)| kind.as_str()).collect();
    assert!(
        kinds.contains(&"message.delta"),
        "no delta frame: {kinds:?}"
    );
    let starts: Vec<&Value> = frames
        .iter()
        .filter(|(kind, _)| kind == "tool.start")
        .map(|(_, payload)| payload)
        .collect();
    let ends: Vec<&Value> = frames
        .iter()
        .filter(|(kind, _)| kind == "tool.end")
        .map(|(_, payload)| payload)
        .collect();
    assert_eq!(starts.len(), 1, "one tool call: {kinds:?}");
    assert_eq!(ends.len(), 1, "one tool result: {kinds:?}");
    assert_eq!(
        starts[0]["tool_id"], ends[0]["tool_id"],
        "the pair's id is what makes one block, not two"
    );
    // What the message cost is not among the frames: the mapping keeps the message's id, its reason and its
    // tool names, and the counts pi reports stay pi's (ADR-0146).
    let end = frames
        .iter()
        .find(|(kind, _)| kind == "message.end")
        .expect("the recorded turn ends a message");
    assert!(
        end.1.get("usage").is_none(),
        "a message.end carried a cost the screen no longer draws: {}",
        end.1
    );
}

/// A prompt with no command ahead of it is not a turn: nothing replays, and the exit is still 0 (an empty stdin is an
/// orderly end, which `the_launch_handshakes…` closes the loop on).
#[test]
fn an_unparseable_command_is_skipped_rather_than_fatal() {
    use std::io::Write as _;
    let mut child = Command::new(env!("CARGO_BIN_EXE_holosmith"))
        .args(["container", "fake-pi"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("the binary runs");
    child
        .stdin
        .as_mut()
        .expect("a piped stdin")
        .write_all(b"not json\n{\"type\":\"get_state\"}\n{\"id\":\"ok\",\"type\":\"get_state\"}\n")
        .expect("the lines are written");
    let output = child.wait_with_output().expect("the fake exits");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        stdout.lines().count(),
        1,
        "only the command with an id is answered, and a line that is not JSON does not kill the process: {stdout}"
    );
    assert!(
        matches!(
            serde_json::from_str::<Value>(stdout.lines().next().unwrap_or_default()),
            Ok(ref value) if value["id"] == "ok"
        ),
        "the answer echoes the id of the command it was given: {stdout}"
    );
}
