//! `holosmith pty`: the terminal's helper, measured as a process.
//!
//! The helper's whole contract is a fact about two streams and one exit status, so the honest place to measure it is
//! a real process over real pipes — `CARGO_BIN_EXE_holosmith` is the binary `cargo test` compiled, and every test here
//! spawns it. What is proved is what a session depends on: the terminal's bytes arrive on stdout with no framing at
//! all, a frame's payload reaches the program's stdin, a resize reaches the terminal **itself** (read back with
//! `stty size` rather than from the helper's bookkeeping), the helper's exit status is the program's, a frame this
//! build does not understand is a refusal with one sentence, and closing the helper's stdin ends the session — in
//! bounded time, with the program hung up and escalated to if it will not go, whichever dispositions the helper
//! happened to be started with.
//!
//! **No daemon, no image and no network.** The program on the terminal is `sh` from this machine, and a pty needs no
//! privilege to allocate. Every read is bounded by [`BOUND`], so a helper that hangs fails the test rather than
//! wedging the suite.
//!
//! **Two tests synchronise on a file, not on a sleep.** A program that wants its input without the terminal echoing it
//! back has to set its own mode first, and the terminal's line discipline echoes until it does. So the child turns echo
//! off and then creates a marker, and the test sends its first frame only after the marker exists — a sleep would be a
//! race that fails once a machine is slow.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use holosmith::pty::{DEFAULT_COLS, DEFAULT_ROWS, Pty, TAG_DATA, TAG_RESIZE};

mod support;

/// How long the helper may take to end anything. Generous, because the first call in a debug build pays the dynamic
/// loader; a bound rather than a sleep, because a hang must fail the test.
const BOUND: Duration = Duration::from_secs(30);

/// The binary these tests spawn: the same file `cargo test` compiled.
fn binary() -> Command {
    Command::new(env!("CARGO_BIN_EXE_holosmith"))
}

/// One data frame, as the server writes it: the tag, a big-endian length, the payload.
fn data(payload: &[u8]) -> Vec<u8> {
    let mut frame = vec![TAG_DATA];
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(payload);
    frame
}

/// One resize frame: rows then columns, each a big-endian `u16`.
fn resize(rows: u16, cols: u16) -> Vec<u8> {
    let mut frame = vec![TAG_RESIZE];
    frame.extend_from_slice(&4u32.to_be_bytes());
    frame.extend_from_slice(&rows.to_be_bytes());
    frame.extend_from_slice(&cols.to_be_bytes());
    frame
}

/// One helper process: its stdin held open, and its two output pipes drained by threads a deadline can bound.
struct Helper {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: Receiver<Vec<u8>>,
    stderr: Receiver<Vec<u8>>,
}

impl Helper {
    /// `holosmith pty --protocol 1 -- <program>`, with the three standard streams piped.
    fn spawn(program: &[&str]) -> Self {
        let mut arguments = vec!["pty", "--protocol", "1", "--"];
        arguments.extend_from_slice(program);
        Self::raw(&arguments)
    }

    /// The helper behind a shell that ignores `SIGHUP` and then `exec`s it.
    ///
    /// An *ignored* disposition survives `exec`, so the helper starts with `SIG_IGN` for the hangup and would pass it
    /// on to the program it forks — the disposition a helper started under `nohup` has, and the one this suite's own
    /// starting disposition must not be able to hide.
    fn ignoring_the_hangup(program: &[&str]) -> Self {
        let mut command = Command::new("sh");
        command.args([
            "-c",
            "trap '' HUP; exec \"$0\" \"$@\"",
            env!("CARGO_BIN_EXE_holosmith"),
            "pty",
            "--protocol",
            "1",
            "--",
        ]);
        command.args(program);
        Self::from_command(command)
    }

    /// The helper with whatever arguments a test needs, for the refusals that happen before a program exists.
    fn raw(arguments: &[&str]) -> Self {
        let mut command = binary();
        command.args(arguments);
        Self::from_command(command)
    }

    /// One helper over `command`, with the three standard streams piped.
    fn from_command(mut command: Command) -> Self {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the binary runs");
        let stdin = child.stdin.take().expect("stdin is piped");
        let stdout = drain(child.stdout.take().expect("stdout is piped"));
        let stderr = drain(child.stderr.take().expect("stderr is piped"));
        Self {
            child,
            stdin: Some(stdin),
            stdout,
            stderr,
        }
    }

    /// Write one frame to the helper's stdin.
    fn send(&mut self, frame: &[u8]) {
        let stdin = self.stdin.as_mut().expect("stdin is still open");
        stdin.write_all(frame).expect("the frame is written");
        stdin.flush().expect("the frame reaches the helper");
    }

    /// Close the helper's stdin, which is how the server ends a session.
    fn close_stdin(&mut self) {
        self.stdin = None;
    }

    /// Wait until `marker` exists: the program has set its own terminal mode and is about to read.
    fn await_marker(&self, marker: &Path) {
        let deadline = Instant::now() + BOUND;
        while !marker.exists() {
            assert!(
                Instant::now() < deadline,
                "{} did not appear within {BOUND:?}",
                marker.display()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The helper's exit status, its stdout and its stderr, with every wait bounded by [`BOUND`].
    fn finish(self) -> (ExitStatus, Vec<u8>, Vec<u8>) {
        self.finish_within(BOUND)
    }

    /// The same with every wait bounded by `bound`, for a test that must fail before the program would have died of
    /// old age.
    fn finish_within(mut self, bound: Duration) -> (ExitStatus, Vec<u8>, Vec<u8>) {
        let stdout = self.receive(Stream::Stdout, bound);
        let stderr = self.receive(Stream::Stderr, bound);
        let status = self.exit(bound);
        (status, stdout, stderr)
    }

    /// One pipe's bytes, or a failed test — and a killed child, so a hang here leaves nothing running.
    fn receive(&mut self, stream: Stream, bound: Duration) -> Vec<u8> {
        let (pipe, name) = match stream {
            Stream::Stdout => (&self.stdout, "stdout"),
            Stream::Stderr => (&self.stderr, "stderr"),
        };
        match pipe.recv_timeout(bound) {
            Ok(bytes) => bytes,
            Err(error) => {
                let _ = self.child.kill();
                panic!("the helper's {name} did not end within {bound:?}: {error}");
            }
        }
    }

    /// The helper's own exit status, waited for until `bound` and then killed: both pipes can end while the process is
    /// still there, so the exit is bounded too rather than blocking on it.
    fn exit(&mut self, bound: Duration) -> ExitStatus {
        let deadline = Instant::now() + bound;
        loop {
            if let Some(status) = self.child.try_wait().expect("the helper is waitable") {
                return status;
            }
            if Instant::now() >= deadline {
                let _ = self.child.kill();
                panic!("the helper did not exit within {bound:?}");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Which of the helper's two output pipes a read is about.
#[derive(Clone, Copy)]
enum Stream {
    Stdout,
    Stderr,
}

/// Read `pipe` to its end on a thread, so the test can bound the wait rather than block forever on it.
fn drain(mut pipe: impl Read + Send + 'static) -> Receiver<Vec<u8>> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = pipe.read_to_end(&mut bytes);
        let _ = sender.send(bytes);
    });
    receiver
}

/// The helper's stdout is the terminal's bytes and nothing else: no header, no length, no tag.
#[test]
fn the_terminals_bytes_are_stdout_with_no_framing() {
    let (status, stdout, stderr) = Helper::spawn(&["sh", "-c", "printf hello"]).finish();
    assert_eq!(status.code(), Some(0), "a clean program is a clean helper");
    assert_eq!(stdout, b"hello", "the helper framed the terminal's bytes");
    assert_eq!(
        stderr, b"",
        "the helper wrote something of its own to stderr"
    );
}

/// A terminal the helper allocates starts at a grid rather than at Docker's `0 0`, so a program never draws a
/// zero-column screen.
#[test]
fn a_terminal_starts_at_eighty_by_twenty_four() {
    let (status, stdout, _) = Helper::spawn(&["sh", "-c", "stty size"]).finish();
    assert_eq!(status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&stdout).trim(),
        "24 80",
        "the default grid is not what the helper promised"
    );
}

/// A data frame's payload is what the program reads from its stdin.
#[test]
fn a_data_frame_reaches_the_programs_stdin() {
    let dir = support::TempDir::new("pty-data");
    let marker = dir.file("ready");
    let script = format!(
        "stty -echo; : > {}; read line; printf '%s' \"$line\"",
        marker.display()
    );
    let mut helper = Helper::spawn(&["sh", "-c", &script]);
    helper.await_marker(&marker);
    helper.send(&data(b"go\n"));
    let (status, stdout, stderr) = helper.finish();
    assert_eq!(status.code(), Some(0));
    assert_eq!(
        stdout, b"go",
        "the frame's payload did not reach the program"
    );
    assert_eq!(stderr, b"");
}

/// A resize frame reaches the **terminal**, which is the only place that can be wrong: the program reads the grid
/// back with `stty size` rather than the helper being asked what it believes.
#[test]
fn a_resize_frame_reaches_the_terminal_itself() {
    let dir = support::TempDir::new("pty-resize");
    let marker = dir.file("ready");
    let script = format!("stty -echo; : > {}; read line; stty size", marker.display());
    let mut helper = Helper::spawn(&["sh", "-c", &script]);
    helper.await_marker(&marker);
    helper.send(&resize(40, 100));
    helper.send(&data(b"go\n"));
    let (status, stdout, _) = helper.finish();
    assert_eq!(status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&stdout).trim(),
        "40 100",
        "the terminal itself does not hold the grid the frame named"
    );
}

/// The program inherits a terminal's signal dispositions rather than the helper's: the Rust runtime ignores `SIGPIPE`,
/// and an ignored signal survives `exec`, so a writer would outlive its reader and this pipeline would never end.
#[test]
fn the_program_dies_of_a_broken_pipe_as_it_would_on_a_terminal() {
    let (status, stdout, _) = Helper::spawn(&["sh", "-c", "yes | head -1; echo done"]).finish();
    assert_eq!(status.code(), Some(0));
    let printed = String::from_utf8_lossy(&stdout);
    let lines: Vec<&str> = printed.lines().collect();
    assert_eq!(
        lines,
        ["y", "done"],
        "the writer outlived its reader, so it read EPIPE instead of dying of the pipe"
    );
}

/// The helper exits with the program's status, which is what keeps `exit.rs`'s three rows true.
#[test]
fn the_helpers_exit_status_is_the_programs() {
    for (script, wanted) in [("exit 0", 0), ("exit 7", 7)] {
        let (status, _, _) = Helper::spawn(&["sh", "-c", script]).finish();
        assert_eq!(status.code(), Some(wanted), "{script}");
    }
    // A program killed by a signal answers the shell's `128 + signo`, which is the convention an operator reads.
    let (status, _, _) = Helper::spawn(&["sh", "-c", "kill -TERM $$"]).finish();
    assert_eq!(
        status.code(),
        Some(128 + 15),
        "a program killed by SIGTERM must answer 143"
    );
}

/// A protocol this build does not know is refused with one sentence, and nothing is written to stdout.
#[test]
fn a_protocol_this_build_does_not_know_is_refused() {
    let output = binary()
        .args(["pty", "--protocol", "2", "--", "sh", "-c", "true"])
        .output()
        .expect("the binary runs");
    assert!(!output.status.success(), "an unknown protocol is not a run");
    assert_eq!(output.stdout, b"", "a refusal writes nothing to stdout");
    let sentence = String::from_utf8_lossy(&output.stderr);
    assert!(sentence.contains("protocol 2"), "{sentence}");
    assert_eq!(sentence.lines().count(), 1, "one sentence: {sentence}");
}

/// `--protocol` is not optional: the launch line names the version, and a helper that guessed one would be the skew
/// the mount exists to remove.
#[test]
fn a_missing_protocol_is_refused() {
    let output = binary()
        .args(["pty", "--", "sh", "-c", "true"])
        .output()
        .expect("the binary runs");
    assert!(!output.status.success());
    assert_eq!(output.stdout, b"");
    let sentence = String::from_utf8_lossy(&output.stderr);
    assert!(sentence.contains("--protocol"), "{sentence}");
}

/// A frame the helper cannot read is a refusal with one sentence rather than a dropped frame: a dropped resize leaves
/// a program drawing at a width nothing else believes in.
#[test]
fn a_frame_the_helper_cannot_read_is_refused_rather_than_dropped() {
    // An unknown tag is refused at its first byte.
    let mut helper = Helper::spawn(&["sh", "-c", "sleep 60"]);
    helper.send(&[9, 0, 0, 0, 0]);
    let (status, stdout, stderr) = helper.finish();
    assert_eq!(status.code(), Some(1), "a refused frame is a failed helper");
    assert_eq!(stdout, b"");
    let sentence = String::from_utf8_lossy(&stderr);
    assert!(sentence.contains("frame tag 9"), "{sentence}");
    assert_eq!(sentence.lines().count(), 1, "one sentence: {sentence}");

    // A resize frame is four bytes, and a length it cannot have is a refusal before the payload is read.
    let mut helper = Helper::spawn(&["sh", "-c", "sleep 60"]);
    let mut wrong = vec![TAG_RESIZE];
    wrong.extend_from_slice(&8u32.to_be_bytes());
    helper.send(&wrong);
    let (status, stdout, stderr) = helper.finish();
    assert_eq!(status.code(), Some(1));
    assert_eq!(stdout, b"");
    let sentence = String::from_utf8_lossy(&stderr);
    assert!(sentence.contains("two `u16`"), "{sentence}");
    assert_eq!(sentence.lines().count(), 1, "one sentence: {sentence}");
}

/// A program that inherits an ignored hangup still ends of the hangup, because the helper's starting disposition is
/// not the session's.
///
/// An *ignored* signal survives `exec`, so a helper started under `nohup` — how a machine's gate runs it, and how any
/// script that outlives its terminal runs it — would hand the program `SIG_IGN` for `SIGHUP` unless the helper's own
/// disposition and the fork's were a terminal's. With that disposition inherited the ending's first stage is discarded:
/// the same closed stdin then ends the program with the escalation's `SIGTERM` (143) instead of the terminal's hangup
/// (129), half a second later, and a program whose shell refuses to trap a signal that was ignored at its start never
/// answers the hangup at all. Both halves are measured through a shell that ignores the hangup before it execs the
/// helper, so neither depends on how this suite was started.
#[test]
fn a_program_inheriting_an_ignored_hangup_still_ends_of_the_hangup() {
    // Far below the program's own 60 seconds and above the helper's longest ending, so a helper that escalates still
    // fits and one that never ends cannot.
    let bound = Duration::from_secs(10);
    let mut helper = Helper::ignoring_the_hangup(&["sh", "-c", "sleep 60"]);
    helper.close_stdin();
    let (status, stdout, _) = helper.finish_within(bound);
    assert_eq!(
        status.code(),
        Some(128 + libc::SIGHUP),
        "the program kept an inherited ignored hangup, so the escalation is what ended it"
    );
    assert_eq!(stdout, b"");

    // And a program that traps the hangup answers it with its own status. A shell whose `SIGHUP` was ignored when it
    // started cannot install the trap at all, so this is the half an inherited disposition removes entirely.
    let dir = support::TempDir::new("pty-inherited-hangup");
    let marker = dir.file("ready");
    let script = format!(
        "trap 'printf bye; exit 3' HUP; : > {}; read line",
        marker.display()
    );
    let mut helper = Helper::ignoring_the_hangup(&["sh", "-c", &script]);
    helper.await_marker(&marker);
    helper.close_stdin();
    let (status, stdout, _) = helper.finish_within(bound);
    assert_eq!(
        status.code(),
        Some(3),
        "the program's own exit code did not survive an inherited ignored hangup"
    );
    assert_eq!(stdout, b"bye");
}

/// Closing the helper's stdin ends it, and the program with it.
#[test]
fn closing_the_helpers_stdin_ends_it_and_the_program_with_it() {
    let mut helper = Helper::spawn(&["sh", "-c", "sleep 60"]);
    helper.close_stdin();
    let (status, stdout, _) = helper.finish();
    // The helper exits only after `waitpid` answered, so the program is gone by the time it exits — and a program
    // hung up by its terminal answers `128 + SIGHUP`. A helper that outlived its stdin would fail the bound above.
    assert_eq!(
        status.code(),
        Some(128 + 1),
        "the hangup the closed stdin caused is not what ended the program"
    );
    assert_eq!(stdout, b"");
}

/// Closing the helper's stdin the instant it is spawned ends it — twenty times in a row, with the program gone.
///
/// The test above is the sentence; this one is the race inside it. The EOF can reach the helper while the program it
/// forked is still between `fork` and `setsid`, and then the process **group** a hangup is addressed to does not exist
/// yet: one `ESRCH`, and a helper that trusted that one signal would sit in `waitpid` for the program's whole minute.
/// Closing with no pause between the spawn and the close is the only way to make a window that narrow a fact rather
/// than a lucky pass — it is the shape that failed once in a suite whose other tests were loading the machine.
#[test]
fn a_closed_stdin_ends_the_helper_before_the_program_would_have() {
    // Far below the program's own 60 seconds and above the helper's longest ending — the hangup's grace and the
    // termination's — so a helper that escalates still fits and one that never ends cannot.
    let bound = Duration::from_secs(10);
    for iteration in 0..20 {
        let mut helper = Helper::spawn(&["sh", "-c", "sleep 60"]);
        helper.close_stdin();
        let started = Instant::now();
        let (status, stdout, _) = helper.finish_within(bound);
        let ended = started.elapsed();
        assert!(
            ended < bound,
            "iteration {iteration}: the helper took {ended:?} to end, and the program it had to hang up would have \
             lived 60 s"
        );
        assert_eq!(
            status.code(),
            Some(128 + libc::SIGHUP),
            "iteration {iteration}: the program did not end of the hangup"
        );
        assert_eq!(stdout, b"", "iteration {iteration}");
    }
}

/// A signal sent before the program has made its process group still reaches the program.
///
/// This is the window the ending above cannot depend on luck to hit. A negative pid names a process group only once
/// the child has returned from `setsid`, and the parent returns from `fork` before the child has done anything at all —
/// so a signal sent from here, with no pump and no thread between the fork and the signal, is the one an ending that
/// trusted the group alone would lose. Twenty of them, and each has to end the program of that one hangup rather than
/// let it run its minute.
#[test]
fn a_signal_reaches_the_program_before_it_has_made_its_group() {
    let command = ["sh", "-c", "sleep 60"].map(OsString::from);
    for iteration in 0..20 {
        let (pty, slave) = Pty::spawn(&command, DEFAULT_ROWS, DEFAULT_COLS).expect("a terminal");
        pty.signal(libc::SIGHUP);
        let deadline = Instant::now() + Duration::from_secs(5);
        let status = loop {
            if let Some(status) = pty.exited().expect("the program is waitable") {
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "iteration {iteration}: the hangup did not reach the program, so it would have run its whole minute"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(
            status,
            128 + libc::SIGHUP,
            "iteration {iteration}: the hangup is not what ended the program"
        );
        // The slave the spawn answers with is the helper's hold on the master; the terminal is done being read here.
        drop(slave);
    }
}

/// A program that answers the hangup ends with its own status, and the bytes it drew on the way out reach the
/// helper's stdout: the output pump is joined before the helper exits, so the ending cannot swallow the terminal's last
/// bytes.
#[test]
fn a_program_that_answers_the_hangup_ends_with_its_own_status_and_its_last_bytes() {
    let dir = support::TempDir::new("pty-hangup");
    let marker = dir.file("ready");
    // The trap is installed before the marker exists, so the hangup cannot arrive at a shell that has not set it.
    let script = format!(
        "trap 'printf bye; exit 3' HUP; : > {}; read line",
        marker.display()
    );
    let mut helper = Helper::spawn(&["sh", "-c", &script]);
    helper.await_marker(&marker);
    helper.close_stdin();
    let (status, stdout, _) = helper.finish();
    assert_eq!(
        status.code(),
        Some(3),
        "the program's own exit code did not survive the hangup"
    );
    assert_eq!(
        stdout, b"bye",
        "the terminal's last bytes were lost to the ending"
    );
}

/// A program that ignores the hangup and `SIGTERM` is killed, and its own children with it.
///
/// Deterministic rather than lucky: nothing can ignore `SIGKILL`, so an exit status of `128 + SIGKILL` is proof that the
/// ending reached its last stage. It is proof of the process **group** too — a child of the program would keep the
/// terminal's slave open and the helper does not exit until the output pump has finished, so a kill that reached only
/// the program would leave the helper bound to a pump that outlives the test.
#[test]
fn a_program_that_ignores_the_hangup_and_term_is_killed_with_its_children() {
    let dir = support::TempDir::new("pty-kill");
    let marker = dir.file("ready");
    // Both dispositions are installed before the marker exists; an ignored signal survives `exec`, so the program's
    // own children ignore them too.
    let script = format!(
        "trap '' HUP TERM; : > {}; while :; do sleep 1; done",
        marker.display()
    );
    let mut helper = Helper::spawn(&["sh", "-c", &script]);
    helper.await_marker(&marker);
    helper.close_stdin();
    let (status, _, _) = helper.finish();
    assert_eq!(
        status.code(),
        Some(128 + libc::SIGKILL),
        "a program that ignores every signal before the last one was not ended by it"
    );
}

/// A program that exits normally while a child of its own still holds the terminal does not hold the helper open.
///
/// The output pump ends at the master's end of file, which needs **every** slave closed, so a program that leaves a
/// child behind — `sleep 300 & exit 0` is what a tool spawning a preview server or a watcher looks like — keeps that
/// pump reading for as long as the child lives. The helper is a session's main process, so an unbounded join there is
/// a session that never ends: the pump is waited for, then the program's process group is hung up and the pump waited
/// for once more, and the status is still the program's own.
///
/// Two halves, because a terminal's hangup is not one. A child that takes the hangup is gone with the program, so the
/// terminal's end of file follows and the last bytes are kept — that is the `sleep 300 & exit 0` shape. A child that
/// **ignores** it is the case the bound exists for: the pump has nothing to reach, and the helper still has to exit.
#[test]
fn a_program_that_leaves_a_child_holding_the_terminal_still_ends_the_helper() {
    // Far below the descendant's own 300 seconds and above the helper's two bounds on the pump, so a helper that waited
    // for the child cannot pass and one that bounds the wait fits inside it.
    let bound = Duration::from_secs(10);
    let dir = support::TempDir::new("pty-descendant");

    // The plain shape: the shell exits 0, its background child holds the terminal, and the hangup takes the child with
    // it. `$!` is that child's pid, written before the shell exits, so the test can say whether it outlived the helper.
    let pidfile = dir.file("descendant");
    let script = format!("sleep 300 & echo $! > {}; exit 0", pidfile.display());
    let started = Instant::now();
    let (status, stdout, stderr) = Helper::spawn(&["sh", "-c", &script]).finish_within(bound);
    let ended = started.elapsed();
    assert_eq!(
        status.code(),
        Some(0),
        "a descendant holding the terminal changed the program's own status"
    );
    assert_eq!(stdout, b"");
    assert_eq!(
        stderr, b"",
        "the helper wrote something of its own to stderr"
    );
    assert!(
        ended < bound,
        "the helper took {ended:?} to exit, and the descendant it was waiting for would have lived 300 s"
    );
    // The hangup is what a terminal's close means, so it is the descendant's as well: nothing is left running on the
    // terminal the helper allocated.
    let pid = std::fs::read_to_string(&pidfile)
        .expect("the shell wrote its background child's pid")
        .trim()
        .to_string();
    await_gone(&pid, bound);

    // The half that proves the bound: the same shape with the hangup ignored, by the program so its child inherits the
    // disposition. The pump can then never reach its end, and the helper must exit with the program's own 0 anyway —
    // inside the bound, because the alternative is a session that outlives its program.
    let ignored = dir.file("ignored-descendant");
    let stop = dir.file("stop");
    let script = format!(
        "trap '' HUP; while [ ! -e {} ]; do sleep 0.05; done & echo $! > {}; exit 0",
        stop.display(),
        ignored.display()
    );
    let started = Instant::now();
    let (status, stdout, stderr) = Helper::spawn(&["sh", "-c", &script]).finish_within(bound);
    let ended = started.elapsed();
    assert_eq!(
        status.code(),
        Some(0),
        "the pump's end changed the program's own status"
    );
    assert_eq!(stdout, b"");
    assert_eq!(stderr, b"");
    assert!(
        ended < bound,
        "the helper took {ended:?} to exit, and the descendant holding its terminal was never going to let go"
    );
    // Still there when the helper exited, which is what makes the bound the reason it did: it was not the pump's end.
    let pid = std::fs::read_to_string(&ignored)
        .expect("the shell wrote its background child's pid")
        .trim()
        .to_string();
    assert!(
        Path::new("/proc").join(&pid).exists(),
        "the descendant {pid} was gone, so this half measured nothing"
    );
    // A child that ignores the hangup is not the terminal's to end: the test says when.
    std::fs::write(&stop, b"").expect("the scratch directory is writable");
    await_gone(&pid, bound);
}

/// Wait until the process named by `pid` is gone, bounded, and fail the test if it outlives the bound.
fn await_gone(pid: &str, bound: Duration) {
    let process = Path::new("/proc").join(pid);
    let deadline = Instant::now() + bound;
    while process.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!process.exists(), "the descendant {pid} outlived the bound");
}
