//! The pty helper: the process that owns a session's terminal and runs one program on it.
//!
//! A session's container has no terminal of its own. Docker gives a container started without a local terminal a
//! `0 0` tty, and nothing outside the container can write a container tty's *input* — the daemon hands a client the
//! output half and not the input half (ADR-0135 D4). So the terminal is allocated **inside** the container by this
//! binary and the program runs on it as the pty's child. `holosmith pty` is that process, a subcommand of the binary
//! that is already built and mounted read-only into the container at its own path, so the helper and the server are
//! one artifact and there is no protocol version to skew (ADR-0136).
//!
//! **This module is the crate's only `unsafe` code, and that is why it exists as a module.** A pty cannot be done
//! from `std`: `/dev/ptmx`, `TIOCSPTLCK`, `TIOCSCTTY`, `TIOCSWINSZ`, `fork`, `setsid` and `waitpid` have no safe
//! API. Every call site is here, behind a safe surface — [`Pty`] and [`read_frame`] — that the command module and the
//! CLI use without one. The workspace denies `unsafe_code`; every item that needs it carries
//! `#[expect(unsafe_code)]`, so a call site that stops being unsafe fails the build instead of leaving an allowance
//! behind.
//!
//! **The two streams are shaped differently, and neither is a record protocol.** The helper's stdout carries the
//! terminal's bytes and nothing else — no header, no length, no tag — because that is the stream the server reads and
//! records (ADR-0135 D2). Its stdin carries frames, because a resize is not bytes: one tag byte, a big-endian
//! four-byte length, then the payload. [`TAG_DATA`] is bytes to write to the master; [`TAG_RESIZE`] is rows and
//! columns as two `u16`, applied with `TIOCSWINSZ` on the master. An unknown tag, or a length the tag cannot have, is
//! a refusal with one sentence rather than a dropped frame — a dropped resize leaves a program drawing at a width
//! nothing else believes in.
//!
//! **The grid starts at 80×24 and the first resize corrects it.** A pty the helper allocates starts at whatever the
//! helper sets, and a program drawing a zero-column screen is the one outcome that is unusable rather than merely
//! wrong, so [`DEFAULT_ROWS`] and [`DEFAULT_COLS`] are set on the master before the child starts. The program sets its
//! own terminal modes — the helper never touches the termios — which is what keeps a full-screen program's raw mode
//! and the helper's writes from fighting.
//!
//! **A frame naming the grid the master already has is dropped rather than applied.** The server sends the session's
//! effective grid to every attached pane, so two panes of one session write the same pair (ADR-0139), and the frame
//! before the first one may name the default this helper already set. A `TIOCSWINSZ` for a pair the master has is a
//! syscall that can change nothing, and the drop is what makes a chatty client cost nothing at the terminal.
//!
//! **The exit status is the program's.** The helper waits for its child and exits with the child's code, so a clean
//! exit still means the agent finished and `crate::exit`'s three rows keep their subject (ADR-0038). A child killed by
//! a signal answers `128 + signo`, which is the shell's convention and the one an operator already reads.
//!
//! **EOF on stdin ends the session, and the helper ends it in bounded time rather than waiting for the program to
//! agree.** It signals what a closed terminal's master means — `SIGHUP`, to the program **and** to its process group,
//! because a program the EOF reached before its `setsid` has no group to signal yet and a program that traps the
//! hangup outlives it — and then escalates on a clock it owns: `SIGTERM` after `HANGUP_GRACE`, `SIGKILL` after
//! `TERM_GRACE` more. Whatever ended the program, the status reported is still the program's. The hangup is the
//! helper's to own, so no disposition it inherited may discard it, and the one that matters is the fork's: `SIGHUP` is
//! set to its default for the length of the fork itself and put back afterwards, because a child inherits its
//! dispositions from the fork, an *ignored* signal is discarded when it arrives rather than left pending, and a program
//! signalled in the instruction after `fork` would otherwise lose the hangup that ended its session to the escalation's
//! later `SIGTERM`. `SIGHUP` and `SIGPIPE` are reset again before the child becomes the program, so what the program
//! starts with is a terminal's dispositions and never a starter's — a helper started under `nohup` would otherwise pass
//! on a `SIG_IGN` for the hangup and change 129 into 143. The helper also holds the terminal's **slave** open for the
//! program's whole life, so the output pump's end of file is the helper's to give once the program has been reaped: a
//! master whose slave was never opened has no end of file at all, and a program that died of the hangup before opening
//! its own would otherwise leave the pump waiting on an answer that never comes. That end of file needs **every** slave
//! closed, and a child the program left behind — a `cmd &` a tool spawned — holds one open, so the wait for the pump is
//! bounded rather than a join: the helper hangs the program's process group up, waits [`PUMP_GRACE`] once more, and
//! exits with the program's own status either way. A descendant that refuses to let go of the terminal can cost the
//! session the terminal's last bytes; it cannot cost it the status.

use std::ffi::{CString, OsString};
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt as _;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// The frame protocol's version: what `--protocol` must name.
///
/// A constant rather than a negotiation, because both ends ship in one binary: the helper *is* a subcommand of the
/// server that runs it, so a version this build does not know is a build that disagrees with itself (ADR-0136).
pub const PROTOCOL: u32 = 1;

/// A data frame: the payload is bytes to write to the master.
pub const TAG_DATA: u8 = 1;

/// A resize frame: the payload is a row count and a column count, each a big-endian `u16`.
pub const TAG_RESIZE: u8 = 2;

/// A frame's header: one tag byte and a big-endian `u32` length.
pub const HEADER: usize = 5;

/// A resize frame's payload: `rows` then `cols`, two bytes each.
pub const RESIZE_BYTES: u32 = 4;

/// The rows a terminal starts with, before the server's first resize frame says otherwise.
pub const DEFAULT_ROWS: u16 = 24;

/// The columns a terminal starts with, before the server's first resize frame says otherwise.
pub const DEFAULT_COLS: u16 = 80;

/// How often the loop looks at the program when nothing has woken it.
///
/// The terminal's bytes and the session's frames wake it as they arrive, so this only bounds how long an exit no pump
/// reports — a program that closed its terminal and kept running — goes unnoticed. One `waitpid` with `WNOHANG` per
/// tick costs a syscall, so twenty of these a second are nothing on a session's container.
const TICK: Duration = Duration::from_millis(50);

/// How long a program has to answer `SIGHUP` before the helper sends `SIGTERM`.
///
/// Short, because `SIGHUP` is the signal a terminal's hangup is and a program that honours it is gone in milliseconds:
/// the grace only has to cover one that traps it and has work left to finish.
const HANGUP_GRACE: Duration = Duration::from_millis(500);

/// How long a program has to answer `SIGTERM` before the helper sends `SIGKILL`.
///
/// Long, because `SIGTERM` is the signal a program is *expected* to clean up on — the convention that gives a stop ten
/// seconds under `docker stop` and ninety under systemd — and a session's program may be flushing a transcript. It is
/// also what bounds the whole ending: this and `HANGUP_GRACE` are the helper's longest wait for a program that answers
/// neither signal.
const TERM_GRACE: Duration = Duration::from_secs(5);

/// How long the output pump has after the program is reaped to reach the terminal's end of file — and how long again
/// after the program's group is hung up — before the helper exits without it.
///
/// The pump's end is the master's end of file, which needs **every** slave closed: the program's, the ones its children
/// inherited, and the helper's own hold on it. A child the program leaves behind keeps one open for as long as it
/// lives, and the helper is a session's main process, so an unbounded wait on the pump is a session that never ends. A
/// second bound after the hangup rather than none, because `SIGHUP` to the group is what a terminal's close means and a
/// descendant that honours it is gone in milliseconds.
const PUMP_GRACE: Duration = Duration::from_secs(1);

/// One stage of ending a program the session has finished with: the signal, and the grace before the next stage.
#[derive(Debug, Clone, Copy)]
struct Stage {
    /// The signal this stage sends.
    signal: libc::c_int,
    /// How long the program has to act on it before the next stage is due; unused after the last, which needs no grace
    /// because nothing can refuse `SIGKILL`.
    grace: Duration,
}

/// The stages that end a program a session has finished with, in order.
///
/// `SIGHUP` first because it is what a terminal's hangup means, `SIGKILL` last because it is the one signal no program
/// can ignore or trap.
const STAGES: [Stage; 3] = [
    Stage {
        signal: libc::SIGHUP,
        grace: HANGUP_GRACE,
    },
    Stage {
        signal: libc::SIGTERM,
        grace: TERM_GRACE,
    },
    Stage {
        signal: libc::SIGKILL,
        grace: TERM_GRACE,
    },
];

/// One frame off the server's side of the helper's stdin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// [`TAG_DATA`]: bytes for the program's stdin.
    Data(Vec<u8>),
    /// [`TAG_RESIZE`]: the grid the program should draw for.
    Resize { rows: u16, cols: u16 },
}

/// Why a frame could not be read, as one sentence.
///
/// A refusal rather than a dropped frame, and one sentence rather than a chain: what a caller does with it is print it
/// and stop, because a frame this build does not understand means the two ends disagree about the protocol.
#[derive(Debug)]
pub enum FrameError {
    /// The stream ended inside a frame: a header that stopped after its tag, or a payload shorter than its length.
    Truncated(&'static str),
    /// A tag byte this protocol has no frame for.
    UnknownTag(u8),
    /// A resize frame whose length is not [`RESIZE_BYTES`].
    ResizeLength(u32),
    /// The stream itself failed to read.
    Io(io::Error),
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated(part) => write!(
                f,
                "the frame stream ended in the middle of a frame's {part}, so the rest of it is lost"
            ),
            Self::UnknownTag(tag) => write!(
                f,
                "frame tag {tag} is not one this protocol has: 1 is data and 2 is a resize"
            ),
            Self::ResizeLength(length) => write!(
                f,
                "a resize frame carries rows and columns as two `u16`, so its length is {RESIZE_BYTES} and \
                 this one says {length}"
            ),
            Self::Io(error) => write!(f, "the frame stream could not be read: {error}"),
        }
    }
}

impl std::error::Error for FrameError {}

impl From<io::Error> for FrameError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Read one frame, or `None` at a frame boundary's EOF.
///
/// EOF is an ending and only a boundary's EOF is one: a stream that stops inside a header or a payload is
/// [`FrameError::Truncated`], because the server closing its end mid-frame is a server that died rather than one that
/// finished. The tag is checked before the length is read, so a frame this build does not understand is refused at
/// its first byte and never mistaken for a length.
pub fn read_frame(input: &mut impl Read) -> Result<Option<Frame>, FrameError> {
    let mut header = [0u8; HEADER];
    if !first_byte(input, &mut header[..1])? {
        return Ok(None);
    }
    let tag = header[0];
    if tag != TAG_DATA && tag != TAG_RESIZE {
        return Err(FrameError::UnknownTag(tag));
    }
    read_exact(input, &mut header[1..], "length")?;
    let length = u32::from_be_bytes([header[1], header[2], header[3], header[4]]);
    if tag == TAG_RESIZE && length != RESIZE_BYTES {
        return Err(FrameError::ResizeLength(length));
    }
    let mut payload = Vec::new();
    input
        .by_ref()
        .take(u64::from(length))
        .read_to_end(&mut payload)?;
    if payload.len() != length as usize {
        return Err(FrameError::Truncated("payload"));
    }
    if tag == TAG_DATA {
        return Ok(Some(Frame::Data(payload)));
    }
    Ok(Some(Frame::Resize {
        rows: u16::from_be_bytes([payload[0], payload[1]]),
        cols: u16::from_be_bytes([payload[2], payload[3]]),
    }))
}

/// Whether one byte was read, or `false` at EOF. A partial read is not a byte, and `Interrupted` is not a failure.
fn first_byte(input: &mut impl Read, byte: &mut [u8]) -> Result<bool, FrameError> {
    loop {
        match input.read(byte) {
            Ok(0) => return Ok(false),
            Ok(_) => return Ok(true),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(FrameError::Io(error)),
        }
    }
}

/// Fill `buffer`, naming which part of the frame ended early when the stream stops first.
fn read_exact(
    input: &mut impl Read,
    buffer: &mut [u8],
    part: &'static str,
) -> Result<(), FrameError> {
    match input.read_exact(buffer) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
            Err(FrameError::Truncated(part))
        }
        Err(error) => Err(FrameError::Io(error)),
    }
}

/// A terminal the helper owns: the master side, and the program running on the slave.
#[derive(Debug)]
pub struct Pty {
    master: File,
    pid: libc::pid_t,
    /// The grid the master was last set to, seeded by [`Pty::spawn`] with the pair it applied before the child started.
    applied: Mutex<(u16, u16)>,
}

impl Pty {
    /// Allocate the terminal, fork, and start `command` on it with `rows`×`cols` as the first grid.
    ///
    /// The child is a session leader with the slave as its controlling terminal and its stdin, stdout and stderr, so
    /// a program that asks whether it has a terminal gets yes. The fork happens before [`run`] spawns any thread, and
    /// what the child does between the fork and the `exec` is async-signal-safe anyway — syscalls, a static sentence
    /// through `write(2)` and `_exit` — so a fork from a process with other threads in it is a fork this already
    /// answers ([`child_failure`]): the premise is a description of the helper's own shape rather than a rule a caller
    /// has to keep. The hangup's disposition is set for the length of the fork without a pump ever seeing it
    /// ([`HangupAtDefault`]): a child inherits from the fork, and a signal that lands in the window between the fork
    /// and the child's own reset is one an ignored child never sees. The child resets that disposition again, beside
    /// `SIGPIPE` and the inherited signal mask, before it becomes the program ([`reset_program_dispositions`]) — which
    /// signals the program has is the terminal's business, never this helper's starter's.
    ///
    /// The answer's second half is the terminal's **slave**, which the caller holds open until the program has been
    /// reaped: that is what gives the master an end of file when the program dies before it has opened a slave of its
    /// own. See [`hold_slave`].
    pub fn spawn(command: &[OsString], rows: u16, cols: u16) -> io::Result<(Self, OwnedFd)> {
        let master = open_master()?;
        set_size(master.as_raw_fd(), rows, cols)?;
        let name = slave_name(&master)?;
        let slave = hold_slave(&name)?;
        let argv = argv(command)?;
        let pid = fork_with_default_hangup(&master, &name, &argv)?;
        Ok((
            Self {
                master: File::from(master),
                pid,
                applied: Mutex::new((rows, cols)),
            },
            slave,
        ))
    }

    /// The terminal's master, as the file the two pumps read and write.
    pub fn master(&self) -> &File {
        &self.master
    }

    /// Write `bytes` to the terminal, as a key press the program reads.
    pub fn write(&self, bytes: &[u8]) -> io::Result<()> {
        let mut master = &self.master;
        master.write_all(bytes)
    }

    /// Read what the terminal has drawn, blocking until there is something or the program closes it.
    pub fn read(&self, buffer: &mut [u8]) -> io::Result<usize> {
        let mut master = &self.master;
        master.read(buffer)
    }

    /// Set the grid the program draws for, which is what delivers `SIGWINCH` to it.
    ///
    /// A pair the master already has is not a syscall: the server sends the session's effective grid to every attached
    /// pane, so the same value arrives from as many panes as are watching, and a pane reporting the size it already
    /// has reaches here too. The lock is held across `TIOCSWINSZ` deliberately — it is a syscall and not an `await`,
    /// and holding it is what keeps the remembered pair and the kernel's from disagreeing when two frames arrive at
    /// once. A failed call leaves the memory alone, so the next frame tries again.
    pub fn resize(&self, rows: u16, cols: u16) -> io::Result<()> {
        let mut applied = self
            .applied
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *applied == (rows, cols) {
            return Ok(());
        }
        set_size(self.master.as_raw_fd(), rows, cols)?;
        *applied = (rows, cols);
        Ok(())
    }

    /// Signal the program, and its process group.
    ///
    /// Both, because each reaches a case the other misses. A negative pid names the process group whose leader is the
    /// child, which is how the program's own children hear a hangup — but that group does not exist until the child has
    /// returned from `setsid`, so a group signal sent a moment earlier answers `ESRCH` and nothing is signalled at all.
    /// A positive pid reaches the program itself, which is the case a hangup sent too early, or to a program that had
    /// not yet made its group, would otherwise lose.
    ///
    /// The answer is not reported: `ESRCH` means the program is already gone, which is the state the caller wanted, and
    /// a signal that fails for another reason leaves the ending nothing to do but send its next stage.
    pub fn signal(&self, signal: libc::c_int) {
        // SAFETY: `kill` is a syscall on a pid this process forked and has not reaped. A negative pid names the process
        // group whose leader it is, which `setsid` made it; a positive one names the process. Either may answer
        // `ESRCH` — no group yet, or a program already gone — and that is deliberately not an error here.
        #[expect(unsafe_code)]
        unsafe {
            libc::kill(-self.pid, signal);
            libc::kill(self.pid, signal);
        }
    }

    /// Hang the program's process group up, for what the program left holding the terminal.
    ///
    /// The **group** and not the program, because this is the message a reaped program cannot be sent: its pid went
    /// back to the kernel with the reaping and may name another process by now, while the group it led still names
    /// exactly its own children — the ones that inherited the terminal and keep the master from its end of file. The
    /// kernel does not give a pid out again while a group still holds it as its id, so this cannot reach a stranger.
    /// `ESRCH` means the group has no member left, which is the state the caller wanted.
    pub fn hang_up_group(&self) {
        // SAFETY: `kill` with a negative pid names a process group, and `self.pid` is the pid this process forked,
        // which `setsid` made the leader of that group. The answer is not reported, for [`Pty::signal`]'s reason.
        #[expect(unsafe_code)]
        unsafe {
            libc::kill(-self.pid, libc::SIGHUP);
        }
    }

    /// The program's exit status if it has ended, or `None` while it is still running.
    ///
    /// `WNOHANG` rather than a blocking `waitpid`, because the loop that calls this has an ending to run: a stage's
    /// deadline is what the helper waits for, and a wait that blocked here would leave a signal no clock to escalate
    /// on. Reaping in this thread is also what keeps a stage from signalling a pid whose number a reaped child had
    /// given back.
    pub fn exited(&self) -> io::Result<Option<i32>> {
        let mut status: libc::c_int = 0;
        loop {
            // SAFETY: `waitpid` on a pid this process forked and has not reaped; `&mut status` is a valid out pointer
            // for the duration of the call, and `WNOHANG` makes it return at once while the child still runs.
            #[expect(unsafe_code)]
            let answer = unsafe { libc::waitpid(self.pid, &mut status, libc::WNOHANG) };
            if answer == self.pid {
                return Ok(Some(exit_status(status)));
            }
            if answer == 0 {
                return Ok(None);
            }
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
    }
}

/// The program's exit status as a shell reports it: its code, or `128 + signo` when a signal ended it.
///
/// `128 + signo` rather than `-signo`, because it is the number `sh` puts in `$?` and the one an operator already
/// knows; a status that is neither — a stopped or continued child, which `waitpid` without `WUNTRACED` cannot
/// produce — answers 1 rather than an invented number.
fn exit_status(status: libc::c_int) -> i32 {
    if libc::WIFEXITED(status) {
        libc::WEXITSTATUS(status)
    } else if libc::WIFSIGNALED(status) {
        128 + libc::WTERMSIG(status)
    } else {
        1
    }
}

/// `posix_openpt`, `grantpt` and `unlockpt`: the master, ready for a slave to be opened.
#[expect(unsafe_code)]
fn open_master() -> io::Result<OwnedFd> {
    // SAFETY: `posix_openpt` takes a flag word and returns a new descriptor or `-1`.
    let fd = unsafe { libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` is a descriptor this call just opened and has not been handed to anything else, so owning it
    // from here is exactly what `OwnedFd` means.
    let master = unsafe { OwnedFd::from_raw_fd(fd) };
    // SAFETY: both take a pty master descriptor and no pointer; each answers 0 or -1.
    if unsafe { libc::grantpt(master.as_raw_fd()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: as above.
    if unsafe { libc::unlockpt(master.as_raw_fd()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(master)
}

/// The slave's name, from `ptsname_r`: `/dev/pts/<n>`, which only this process can open until it is unlocked.
#[expect(unsafe_code)]
fn slave_name(master: &OwnedFd) -> io::Result<CString> {
    let mut buffer = [0 as libc::c_char; 128];
    // SAFETY: the buffer is 128 bytes this frame owns, and `ptsname_r` writes at most that many bytes including the
    // terminator; it answers an errno number rather than setting one.
    let answer = unsafe { libc::ptsname_r(master.as_raw_fd(), buffer.as_mut_ptr(), buffer.len()) };
    if answer != 0 {
        return Err(io::Error::from_raw_os_error(answer));
    }
    let length = buffer
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(buffer.len());
    let bytes = buffer[..length]
        .iter()
        .map(|&byte| byte as u8)
        .collect::<Vec<u8>>();
    CString::new(bytes).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "the terminal's slave name is not a C string",
        )
    })
}

/// The program and its arguments as the C strings `execvp` takes.
fn argv(command: &[OsString]) -> io::Result<Vec<CString>> {
    command
        .iter()
        .map(|word| {
            CString::new(word.as_os_str().as_bytes()).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "a program name or argument carries a NUL byte, which cannot be one",
                )
            })
        })
        .collect()
}

/// Open the terminal's slave, which the caller holds until the program has been reaped.
///
/// A master has no end of file until a slave has been opened at least once: a read on a master whose slave never
/// existed blocks for as long as the master is open. That state is reachable in the ending this module implements —
/// the program can die of the session's hangup before it has opened the slave that is its own stdin — so the helper
/// holds a slave from before the fork, and closing it after the program is reaped is what makes the output pump's end
/// of file the helper's to give rather than the kernel's to withhold.
///
/// `O_NOCTTY` because a helper that happens to be a session leader must not make the terminal its own controlling one,
/// and `O_CLOEXEC` so the child's copy of this descriptor does not travel into the program.
#[expect(unsafe_code)]
fn hold_slave(name: &CString) -> io::Result<OwnedFd> {
    // SAFETY: `name` is a NUL-terminated string of this terminal's slave that outlives the call; `open` answers a new
    // descriptor or `-1`.
    let fd = unsafe {
        libc::open(
            name.as_ptr(),
            libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` was opened by the call above and has not been handed to anything else, so owning it from here is
    // exactly what `OwnedFd` means.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Give the program the signal dispositions a terminal's program has, and its signal **mask**, rather than the ones the
/// helper was started with.
///
/// An *ignored* disposition survives `exec`, so every signal this process was told to ignore would reach the program as
/// `SIG_IGN` — which is not what a program on a terminal gets, and changes how a session ends:
///
/// - `SIGPIPE`, because the Rust runtime ignores it in the helper: without the reset a writer reads `EPIPE` where a
///   program on a terminal dies of the broken pipe.
/// - `SIGHUP`, because the hangup is this helper's own signal, the first of [`STAGES`].
///
/// The hangup's **mechanism** is [`HangupAtDefault`], which sets its default before the fork: a child that inherited an
/// ignored disposition can lose a hangup sent in the instruction after `fork` returns, because an ignored signal is
/// discarded at delivery rather than left pending. This reset is the second line, and it is worth keeping because it is
/// the disposition the program itself starts with: it holds whatever happens on the parent's side of the fork, and it
/// is the one statement that says a program's signals are the program's. Without it, a hangup whose disposition the
/// fork-time reset never reached does nothing, `SIGTERM` arrives `HANGUP_GRACE` later, and the status is the
/// escalation's 143 instead of the hangup's 129; a shell whose hangup was ignored at its start cannot even trap it.
///
/// The **mask** is reset with the dispositions, because an inherited *blocked* signal survives `exec` just as
/// faithfully as an inherited ignored one and stays pending rather than being discarded: a helper started by something
/// that blocked `SIGHUP` would hand the program a hangup it cannot receive until it unblocks it, so the ending's first
/// stage would leave the program running and `SIGTERM` would answer 143 — the same failure the disposition resets are
/// here to prevent, from the same direction. The empty set is the mask a program started from a terminal has.
///
/// Nothing else is touched. `SIGINT`, `SIGQUIT` and `SIGTERM` are the program's own business, and [`Escalation`]
/// already bounds a program that refuses every signal it can refuse. Called in the child only, and `SIGPIPE` only here:
/// the helper's own dispositions are its starter's to give, and its own write to a closed stdout must stay an error
/// rather than a death.
#[expect(unsafe_code)]
fn reset_program_dispositions() {
    // SAFETY: `signal` with `SIG_DFL` on a signal this process has not caught takes no pointer argument; a failure
    // answers `SIG_ERR`, which leaves the inherited disposition and is no worse than not asking.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
        libc::signal(libc::SIGHUP, libc::SIG_DFL);
    }
    // SAFETY: a zeroed `sigset_t` is the empty set — every signal unblocked — and `SIG_SETMASK` reads it through the
    // first pointer, which is a live local for the call, and writes no previous mask because the third argument is
    // `NULL`. It cannot fail in that form, and a mask that was not set is no worse than not asking.
    unsafe {
        let empty: libc::sigset_t = std::mem::zeroed();
        libc::sigprocmask(libc::SIG_SETMASK, &empty, std::ptr::null_mut());
    }
}

/// This process's hangup at its default for the length of one fork, put back when it goes away.
///
/// **The fork-time disposition is what makes the hangup reliable.** A child inherits its dispositions from the fork, so
/// a disposition set in the child is one it can lose a signal to: the fork returns here and a caller that signals the
/// program in its next instruction has a window from there to the child's first instruction, and an *ignored* signal is
/// discarded when it is delivered rather than left pending. That window is where a session's ending once began — the
/// escalation covers it with `SIGTERM`, which turns a hung-up program's 129 into 143 and kills a program that meant to
/// answer the hangup with its own code. So the default is set here, immediately before `fork`, and put back
/// immediately after it: **no thread ever runs with a disposition the helper was not started with**, because the fork
/// and its waiter happen before [`run`] spawns a pump, and a guard is what makes the `-1` path put it back too.
///
/// A `SIGHUP` that arrives **during** the window ends the helper by its default action, and that is the right answer:
/// it is a hangup of the terminal this helper owns, and a helper whose server is gone has no session left to serve.
/// Nothing in this design sends it one — the server closes the helper's stdin — so a hangup here is a signal from
/// outside the session's own shape, and the default is the answer an operator's `kill -HUP` should get.
#[derive(Debug)]
struct HangupAtDefault {
    /// The disposition [`HangupAtDefault::set`] answered, or `SIG_ERR` when it answered none: nothing to put back.
    previous: libc::sighandler_t,
}

impl HangupAtDefault {
    /// Set this process's hangup to its default, and remember what to put back.
    fn set() -> Self {
        Self {
            previous: hangup_at_default(),
        }
    }
}

impl Drop for HangupAtDefault {
    fn drop(&mut self) {
        restore_hangup(self.previous);
    }
}

/// `SIG_DFL` for `SIGHUP` now, and the disposition it replaced.
#[expect(unsafe_code)]
fn hangup_at_default() -> libc::sighandler_t {
    // SAFETY: `signal` with `SIG_DFL` on a signal this process has not caught takes no pointer argument; the previous
    // disposition is what it answers, and a failure answers `SIG_ERR` rather than a disposition to put back.
    unsafe { libc::signal(libc::SIGHUP, libc::SIG_DFL) }
}

/// Put back the disposition [`hangup_at_default`] answered, if it answered one.
#[expect(unsafe_code)]
fn restore_hangup(previous: libc::sighandler_t) {
    if previous == libc::SIG_ERR {
        return;
    }
    // SAFETY: `previous` is the disposition `signal` handed back a moment ago in this process, and restoring it takes
    // no pointer argument.
    unsafe { libc::signal(libc::SIGHUP, previous) };
}

/// Fork as [`fork_child`] does, with the hangup at its default in **both** processes from the instant of the fork.
fn fork_with_default_hangup(
    master: &OwnedFd,
    name: &CString,
    argv: &[CString],
) -> io::Result<libc::pid_t> {
    // Dropped on both paths, so a fork that fails leaves the helper with the disposition it was started with.
    let _default_hangup = HangupAtDefault::set();
    fork_child(master, name, argv)
}

/// Fork; the child becomes a session leader on the slave and execs the program, and the parent answers its pid.
#[expect(unsafe_code)]
fn fork_child(master: &OwnedFd, name: &CString, argv: &[CString]) -> io::Result<libc::pid_t> {
    let pointers = argv
        .iter()
        .map(|word| word.as_ptr())
        .chain(std::iter::once(std::ptr::null()))
        .collect::<Vec<*const libc::c_char>>();
    let master_fd = master.as_raw_fd();
    // SAFETY: `fork` takes no arguments. What the child runs before the `exec` is async-signal-safe — the syscalls
    // below, a static sentence through `write(2)` and `_exit` — so a caller that forks from a process with other
    // threads in it is answered, and `argv`'s pointers are built here rather than in the child.
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        return Err(io::Error::last_os_error());
    }
    if pid > 0 {
        return Ok(pid);
    }
    // The child. Every branch below either execs or exits; nothing returns to the caller.
    // SAFETY: `master_fd` is the parent's descriptor and the child does not need it: it opens the slave itself, and
    // holding the master would keep the terminal alive after the helper's copy closes.
    unsafe { libc::close(master_fd) };
    // SAFETY: `setsid` takes no arguments and answers -1 on failure.
    if unsafe { libc::setsid() } < 0 {
        child_failure("become the terminal's session leader");
    }
    // A terminal's dispositions, at the program's exec: the second line of the hangup's (the fork's own disposition is
    // the mechanism, `HangupAtDefault`) and the only place `SIGPIPE` is reset. See `reset_program_dispositions`.
    reset_program_dispositions();
    // SAFETY: `name` is a NUL-terminated string that outlives the call, and `O_RDWR` opens the slave for both
    // directions.
    let slave = unsafe { libc::open(name.as_ptr(), libc::O_RDWR) };
    if slave < 0 {
        child_failure("open the terminal's slave");
    }
    // SAFETY: `TIOCSCTTY` takes the descriptor and an ignored integer; it is what makes the terminal the controlling
    // one, so the program's `SIGHUP` and `SIGINT` come from it.
    if unsafe { libc::ioctl(slave, libc::TIOCSCTTY, 0) } < 0 {
        child_failure("make the terminal the controlling one");
    }
    for target in [libc::STDIN_FILENO, libc::STDOUT_FILENO, libc::STDERR_FILENO] {
        // SAFETY: `dup2` copies `slave` onto a standard descriptor; both are descriptors this child owns.
        if unsafe { libc::dup2(slave, target) } < 0 {
            child_failure("attach the terminal to the program's stdio");
        }
    }
    if slave > libc::STDERR_FILENO {
        // SAFETY: the three copies are in place, so the original is a descriptor this child no longer needs.
        unsafe { libc::close(slave) };
    }
    // SAFETY: `pointers` is NUL-terminated, every element is a NUL-terminated string, and the first is the program.
    unsafe { libc::execvp(pointers[0], pointers.as_ptr()) };
    child_failure("run the program");
}

/// What the child says on its terminal when it cannot become the program, then exits 127.
///
/// 127 is the shell's "the command could not be executed", so a typo in the launch line is a fact the exit classifier
/// reports rather than a child that looks like a clean exit. The sentence goes to stderr, which is the terminal by
/// this point, so it is part of the session's own bytes.
///
/// The write is a raw `write(2)` of a static prefix, the caller's static sentence and a newline, and the exit is
/// `_exit`: this runs between `fork` and `exec`, so it may call only what is async-signal-safe — no allocator and no
/// `std`'s stdio, whose lock another thread may have held at the fork. The OS's own sentence for the failure is left
/// out for the same reason, since formatting it is not one of those calls; what the child could not do is what an
/// operator reads the launch line against.
fn child_failure(what: &'static str) -> ! {
    let prefix = b"holosmith pty: could not ";
    // SAFETY: each `write` reads bytes through a pointer for the length given — a static prefix, a `'static` sentence
    // and a static newline — and fd 2 is the terminal by this point in most paths and the inherited descriptor
    // otherwise. A short or failed write has nothing left to report to, so its answer is ignored.
    #[expect(unsafe_code)]
    unsafe {
        libc::write(libc::STDERR_FILENO, prefix.as_ptr().cast(), prefix.len());
        libc::write(libc::STDERR_FILENO, what.as_ptr().cast(), what.len());
        libc::write(libc::STDERR_FILENO, b"\n".as_ptr().cast(), 1);
    }
    // SAFETY: `_exit` takes a status and does not return. It is the exit this child needs: no `atexit` handler and no
    // stdio flush, so no lock the fork could have caught held.
    #[expect(unsafe_code)]
    unsafe {
        libc::_exit(127)
    }
}

/// `TIOCSWINSZ` on `fd`: the grid the program draws for, and the `SIGWINCH` that tells it the grid moved.
#[expect(unsafe_code)]
fn set_size(fd: libc::c_int, rows: u16, cols: u16) -> io::Result<()> {
    let size = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: `TIOCSWINSZ` reads a `winsize` through the pointer, which is a live local for the call; `fd` is a
    // terminal descriptor this process owns.
    let answer = unsafe { libc::ioctl(fd, libc::TIOCSWINSZ, &size) };
    if answer < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The running binary's own path, canonicalised: what a session's container mounts to get the helper.
///
/// `std::env::current_exe()` on Linux reads `/proc/self/exe`, which the kernel resolves, so a daemon started through
/// `<root>/current/holosmith` already names the release's file; `canonicalize` makes that explicit for a tree whose
/// release path is itself a link. A bind resolves to an **inode**, so a release replaced underneath a live session
/// leaves that session's helper running the bytes it started with, and a pruned release does not break a container
/// already running (ADR-0136).
///
/// A process that cannot read its own path answers the **empty** path, which is on no disk: a path this process cannot
/// name is a path that is not there, so [`crate::container::Mounts::check`] refuses the create with its own sentence
/// and the session fails with a sentence rather than starting. `/proc/self/exe` is not an answer to that — it exists on
/// every Linux host, so the check would pass, and the daemon resolves a bind source in **its own** namespace, mounting
/// `dockerd`'s executable into the container instead of the server's.
pub fn binary_path() -> PathBuf {
    let Ok(exe) = std::env::current_exe() else {
        return PathBuf::new();
    };
    std::fs::canonicalize(&exe).unwrap_or(exe)
}

/// What a pump reports: the terminal has stopped giving bytes, or refused them, or the server's stdin has ended, or a
/// frame this build refuses. The program's own exit is not a message — it is the loop's to see, with [`Pty::exited`].
enum Ending {
    /// The output pump has ended: the master reached end of file, or the server's end of its pipe went away. This is
    /// the message the helper waits for after it has reaped the program.
    Closed,
    /// The terminal refused a frame's write, because the program has hung it up: there is nothing left to feed it, and
    /// the reaping is what ends the session. Not [`Ending::Closed`], which is the **output** pump's word — that pump is
    /// still reading, and its end is a question the frame stream does not answer.
    Unwritable,
    /// The server closed the helper's stdin, which is the end of the session.
    Eof,
    /// A frame this build does not understand: a refusal, and one sentence.
    Refused(FrameError),
}

/// Ending a program the session has finished with: which stage is next, and when it is due.
///
/// The clock is the helper's own — one `kill` and one deadline per stage — because `waitpid` has none: an ending that
/// waited inside the wait is unbounded whenever a signal was lost or a program ignores it, and that is exactly the
/// program a session's end must not be able to hold open.
#[derive(Debug)]
struct Escalation {
    /// How many stages have been sent, which is the index of the next one in [`STAGES`].
    sent: usize,
    /// When the next stage is due.
    due: Instant,
}

impl Escalation {
    /// Start one whose first stage is already due, so the loop's next turn sends the hangup.
    fn start(now: Instant) -> Self {
        Self { sent: 0, due: now }
    }

    /// How long until the next stage is due, or `None` once every stage has been sent.
    fn remaining(&self, now: Instant) -> Option<Duration> {
        if self.sent >= STAGES.len() {
            return None;
        }
        Some(self.due.saturating_duration_since(now))
    }

    /// The signal that is due at `now`, if one is; the grace before the next stage starts at `now`.
    fn due(&mut self, now: Instant) -> Option<libc::c_int> {
        if now < self.due {
            return None;
        }
        let stage = *STAGES.get(self.sent)?;
        self.sent += 1;
        self.due = now + stage.grace;
        Some(stage.signal)
    }
}

/// `holosmith pty`: run `command` on a terminal of its own, carry the frames in and the bytes out, and exit as it did.
pub fn run(protocol: u32, command: &[OsString]) -> ExitCode {
    if protocol != PROTOCOL {
        eprintln!(
            "holosmith pty: protocol {protocol} is not this build's ({PROTOCOL}): the helper is a subcommand of the \
             server that runs it, so the two ship together and a version this one does not know is a build that \
             disagrees with itself"
        );
        return ExitCode::FAILURE;
    }
    if command.is_empty() {
        eprintln!(
            "holosmith pty: there is no program to run: the terminal's program goes after `--`"
        );
        return ExitCode::FAILURE;
    }
    let (pty, slave) = match Pty::spawn(command, DEFAULT_ROWS, DEFAULT_COLS) {
        Ok((pty, slave)) => (std::sync::Arc::new(pty), slave),
        Err(error) => {
            eprintln!("holosmith pty: the terminal could not be allocated: {error}");
            return ExitCode::FAILURE;
        }
    };
    let (sender, endings) = mpsc::channel::<Ending>();
    let output = {
        let pty = std::sync::Arc::clone(&pty);
        let sender = sender.clone();
        std::thread::spawn(move || copy_terminal(&pty, &sender))
    };
    // The input pump is detached rather than joined: it may be blocked on a stdin the server holds open after the
    // session's end, and the process exiting is what ends it.
    {
        let pty = std::sync::Arc::clone(&pty);
        let sender = sender.clone();
        std::thread::spawn(move || feed_terminal(&pty, &sender));
    }
    let mut status = None;
    let mut ending: Option<Escalation> = None;
    let mut refused = false;
    // Whether the output pump has said it ended, which is what the wait after the reaping starts from.
    let mut closed = false;
    loop {
        // The program is reaped here, in this thread, and not on one of its own: a stage that signalled a pid a reaper
        // had already collected could reach whatever process was given that number next, and one thread cannot reap
        // and signal at once.
        match pty.exited() {
            Ok(Some(answer)) => {
                status = Some(Ok(answer));
                break;
            }
            Ok(None) => {}
            Err(error) => {
                status = Some(Err(error));
                break;
            }
        }
        let now = Instant::now();
        // Bounded by the next stage of a running ending and by the tick, so no message and no signal is waited for
        // longer than the helper can justify.
        let waiting = ending
            .as_ref()
            .and_then(|ending| ending.remaining(now))
            .map_or(TICK, |left| left.min(TICK));
        match endings.recv_timeout(waiting) {
            // Remembered rather than acted on: the pump's end is what the wait after the reaping needs, and the program
            // is what ends the session.
            Ok(Ending::Closed) => closed = true,
            // The terminal is closed, so there is nothing left to feed it. The loop's reaping is what ends the session
            // either way, and the output pump's own end is the message above.
            Ok(Ending::Unwritable) => {}
            Ok(Ending::Eof) => {
                // The server closed the helper's stdin, which is the session over: the program is hung up, and
                // escalated to if it does not answer.
                ending.get_or_insert_with(|| Escalation::start(now));
            }
            Ok(Ending::Refused(error)) => {
                // A refusal is already the end of the session: one sentence, and the same ending, so a program that
                // ignores the hangup must not be able to keep the helper alive after it. The sentence is where the
                // frame's own failure is reported; the exit status is a failed helper either way.
                eprintln!("holosmith pty: {error}");
                refused = true;
                ending.get_or_insert_with(|| Escalation::start(now));
            }
            Err(RecvTimeoutError::Timeout) => {}
            // Unreachable while two senders live, and a channel with none has no status to report.
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if let Some(ending) = &mut ending
            && let Some(signal) = ending.due(Instant::now())
        {
            pty.signal(signal);
        }
    }
    // The program is reaped, so the terminal's slave the helper held is closed: the terminal's last bytes reach the
    // server only once the output pump has written them, so the pump is waited for before exiting — but for a bounded
    // time, because its end of file needs **every** slave closed and a child the program left behind holds one open for
    // as long as it lives. The helper is a session's main process, so waiting for that child is waiting for the session.
    // The slave is dropped first because the helper's own hold is part of what keeps that end of file back: a program
    // that died before it opened a slave of its own would otherwise leave the pump waiting for an end that never comes.
    drop(slave);
    let mut ended = closed || pump_ended(&endings, PUMP_GRACE);
    if !ended {
        // What a terminal's close means, to the only thing still there: the program itself has been reaped, so its pid
        // is the kernel's again and the process group it led is what a hangup can still reach.
        pty.hang_up_group();
        ended = pump_ended(&endings, PUMP_GRACE);
    }
    // Joined only once it has said it ended. A pump still waiting on a descendant's terminal is one the process's own
    // exit ends, and the terminal's last bytes are lost that way — only when a descendant refuses to let go of the
    // terminal, which is exactly the case where waiting for them is waiting for that descendant's whole life.
    if ended {
        let _ = output.join();
    }
    if refused {
        return ExitCode::FAILURE;
    }
    match status {
        Some(Ok(code)) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        _ => {
            eprintln!("holosmith pty: the terminal's program could not be waited for");
            ExitCode::FAILURE
        }
    }
}

/// Copy the terminal's bytes to the helper's stdout, and say when the terminal has closed.
///
/// `Ending::Closed` is this pump's end, and it is the only sender of it: the message is the helper's one statement that
/// the terminal's last bytes have been written, so what arrives on it from anywhere else would be a different fact
/// wearing its name.
///
/// A write that fails is the server gone: the session is over either way, so the pump stops and the exit is the
/// program's to answer. `EIO` from a read is the last slave having closed — the program's, the ones its children
/// inherited, and the one the helper held until it reaped the program — which is this pump's end and not an error.
fn copy_terminal(pty: &Pty, sender: &Sender<Ending>) {
    let mut stdout = io::stdout().lock();
    let mut buffer = [0u8; 8192];
    loop {
        match pty.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                if stdout.write_all(&buffer[..count]).is_err() || stdout.flush().is_err() {
                    break;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    let _ = sender.send(Ending::Closed);
}

/// Read the server's frames and carry each to the terminal, and say how the stream ended.
fn feed_terminal(pty: &Pty, sender: &Sender<Ending>) {
    let mut stdin = io::stdin().lock();
    loop {
        match read_frame(&mut stdin) {
            Ok(None) => {
                let _ = sender.send(Ending::Eof);
                return;
            }
            Ok(Some(Frame::Data(bytes))) => {
                // A terminal the program has closed refuses the write, which is the same ending as its EOF for the
                // frames: there is nothing left to feed.
                if pty.write(&bytes).is_err() {
                    let _ = sender.send(Ending::Unwritable);
                    return;
                }
            }
            Ok(Some(Frame::Resize { rows, cols })) => {
                if pty.resize(rows, cols).is_err() {
                    let _ = sender.send(Ending::Unwritable);
                    return;
                }
            }
            Err(error) => {
                let _ = sender.send(Ending::Refused(error));
                return;
            }
        }
    }
}

/// Wait, bounded by `bound`, for the output pump to say it has ended.
///
/// The channel carries the input pump's messages too, so a message that is not [`Ending::Closed`] is skipped with the
/// bound still running: those start an ending the loop has already acted on, and the pump's end is what is waited for
/// here. A channel with no sender left answers `true`, because a pump that is gone has ended.
fn pump_ended(endings: &Receiver<Ending>, bound: Duration) -> bool {
    let deadline = Instant::now() + bound;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match endings.recv_timeout(left) {
            Ok(Ending::Closed) => return true,
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => return false,
            Err(RecvTimeoutError::Disconnected) => return true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame as the server writes it: the tag, a big-endian length, the payload.
    fn frame(tag: u8, payload: &[u8]) -> Vec<u8> {
        let mut bytes = vec![tag];
        bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        bytes.extend_from_slice(payload);
        bytes
    }

    #[test]
    fn a_data_frame_is_the_bytes_it_carries() {
        let bytes = frame(TAG_DATA, b"ls\r");
        let mut input = bytes.as_slice();
        assert_eq!(
            read_frame(&mut input).expect("a well-formed frame"),
            Some(Frame::Data(b"ls\r".to_vec()))
        );
        // A zero-length data frame is a frame that writes nothing, not a malformed one.
        let bytes = frame(TAG_DATA, b"");
        let mut empty = bytes.as_slice();
        assert_eq!(
            read_frame(&mut empty).expect("an empty frame"),
            Some(Frame::Data(Vec::new()))
        );
        assert_eq!(read_frame(&mut empty).expect("the end"), None);
    }

    #[test]
    fn a_resize_frame_is_rows_then_columns_as_two_u16() {
        let mut payload = Vec::new();
        payload.extend_from_slice(&40u16.to_be_bytes());
        payload.extend_from_slice(&100u16.to_be_bytes());
        let bytes = frame(TAG_RESIZE, &payload);
        let mut input = bytes.as_slice();
        assert_eq!(
            read_frame(&mut input).expect("a well-formed resize"),
            Some(Frame::Resize {
                rows: 40,
                cols: 100
            })
        );
    }

    #[test]
    fn an_eof_at_a_frame_boundary_ends_the_stream() {
        let mut input = [].as_slice();
        assert_eq!(read_frame(&mut input).expect("an ending"), None);
    }

    #[test]
    fn a_tag_this_protocol_does_not_have_is_refused_at_its_first_byte() {
        // Refused before the length is read, so a tag nobody knows cannot be mistaken for one.
        let mut input = [9u8, 0, 0, 0, 4].as_slice();
        let error = read_frame(&mut input).expect_err("an unknown tag");
        assert!(matches!(error, FrameError::UnknownTag(9)), "{error}");
        assert!(error.to_string().contains("1 is data and 2 is a resize"));
    }

    #[test]
    fn a_frame_that_stops_inside_its_header_is_truncated() {
        // The tag alone, then EOF: the length never arrived.
        let mut input = [TAG_DATA].as_slice();
        let error = read_frame(&mut input).expect_err("a header that stopped");
        assert!(matches!(error, FrameError::Truncated("length")), "{error}");
    }

    #[test]
    fn a_frame_that_stops_inside_its_payload_is_truncated() {
        // The length says four bytes and the stream carries two.
        let mut input = [TAG_DATA, 0, 0, 0, 4, b'o', b'k'].as_slice();
        let error = read_frame(&mut input).expect_err("a payload that stopped");
        assert!(matches!(error, FrameError::Truncated("payload")), "{error}");
    }

    #[test]
    fn a_resize_frame_whose_length_is_not_four_is_refused() {
        let bytes = frame(TAG_RESIZE, &[0, 40, 0, 100, 0, 0]);
        let mut input = bytes.as_slice();
        let error = read_frame(&mut input).expect_err("a resize of six bytes");
        assert!(matches!(error, FrameError::ResizeLength(6)), "{error}");
        assert!(error.to_string().contains("two `u16`"));
    }

    #[test]
    fn a_resize_to_the_grid_the_master_already_has_is_not_a_syscall() {
        // The master here is not a terminal, which is what makes the *absence* of a syscall measurable: `TIOCSWINSZ`
        // on this descriptor answers `ENOTTY`, so a pair the pty is already at can only answer `Ok` if nothing
        // reached the kernel — which is the fact a second pane's frame and a repeated report depend on. The seeded
        // pair is the one `spawn` applies before the child starts, which is why the first frame may name the default.
        let pty = Pty {
            master: File::open("/dev/null").expect("/dev/null is a file"),
            pid: 0,
            applied: Mutex::new((DEFAULT_ROWS, DEFAULT_COLS)),
        };
        assert!(
            pty.resize(DEFAULT_ROWS, DEFAULT_COLS).is_ok(),
            "the grid spawn set is already applied"
        );
        let refused = pty.resize(DEFAULT_ROWS, DEFAULT_COLS + 1).expect_err(
            "a pair the master does not have reaches the kernel, which refuses this descriptor",
        );
        assert_eq!(refused.raw_os_error(), Some(libc::ENOTTY));
        // A call that failed left the memory alone, so the pair is tried again rather than quietly believed.
        assert!(pty.resize(DEFAULT_ROWS, DEFAULT_COLS + 1).is_err());
    }

    #[test]
    fn an_ending_nobody_answers_escalates_to_term_and_then_kill() {
        let start = Instant::now();
        let mut ending = Escalation::start(start);
        // The hangup is due the moment the session is over: there is nothing to wait for before it.
        assert_eq!(ending.remaining(start), Some(Duration::ZERO));
        assert_eq!(ending.due(start), Some(libc::SIGHUP));
        assert_eq!(ending.remaining(start), Some(HANGUP_GRACE));
        // No stage goes before its time...
        assert_eq!(
            ending.due(start + HANGUP_GRACE - Duration::from_millis(1)),
            None
        );
        assert_eq!(ending.due(start + HANGUP_GRACE), Some(libc::SIGTERM));
        assert_eq!(ending.remaining(start + HANGUP_GRACE), Some(TERM_GRACE));
        assert_eq!(
            ending.due(start + HANGUP_GRACE + TERM_GRACE - Duration::from_millis(1)),
            None
        );
        assert_eq!(
            ending.due(start + HANGUP_GRACE + TERM_GRACE),
            Some(libc::SIGKILL)
        );
        // ...and `SIGKILL` is the last one: nothing can refuse it, so there is no stage after it and no deadline left
        // for the loop to wake on.
        assert_eq!(ending.remaining(start + HANGUP_GRACE + TERM_GRACE), None);
        assert_eq!(
            ending.due(start + HANGUP_GRACE + TERM_GRACE + Duration::from_secs(3600)),
            None
        );
        // The whole ending is the two graces, which is what makes a closed stdin's end a bound rather than a hope —
        // and it has to stay under the bound a session's end is measured against.
        assert!(HANGUP_GRACE + TERM_GRACE < Duration::from_secs(10));
    }

    #[test]
    fn an_exit_status_is_the_programs_own() {
        // A clean exit is its code, which is what keeps `exit.rs`'s three rows true.
        assert_eq!(exit_status(libc::W_EXITCODE(0, 0)), 0);
        assert_eq!(exit_status(libc::W_EXITCODE(7, 0)), 7);
        // A signal's wait status is the signal number in its low byte, and the answer is the shell's `128 + signo`:
        // a program killed by SIGTERM is 143 rather than -15.
        assert_eq!(exit_status(libc::SIGTERM), 128 + libc::SIGTERM);
        // A stopped child is not an exit at all; the helper answers a failure rather than inventing a number.
        assert_eq!(exit_status(libc::W_STOPCODE(libc::SIGSTOP)), 1);
    }
}
