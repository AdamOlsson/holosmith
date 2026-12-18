//! Exit classification: what "the container stopped" means for the row (spec item 6).
//!
//! Spec item 6 replaces the earlier clean-exit-means-ended rule with three answers, and the middle one is why the
//! expected-stop flag exists:
//!
//! | The server had recorded a stop | The container's exit code | The session |
//! | --- | --- | --- |
//! | yes | any | `stopped` — the exit is the consequence of our own stop |
//! | no | 0 | `stopped`, with reason `pi_exit` — the agent finished and nothing else happened |
//! | no | anything else | `error`, with the exit code and the last thing the terminal drew as its reason |
//!
//! [`classify`] is that table as a **pure function** with no I/O, so the three cases (and the flag-cleared one) are
//! proved by unit tests rather than by driving a container. [`Exits::record`] is what applies an answer: it consumes
//! the flag, moves the row through the one state function, and keeps the terminal's bytes in the session's log.
//!
//! **The three rows keep their subject because the helper exits with pi's status.** The container's main process is
//! `holosmith pty`, which runs pi on a pty it owns and exits with pi's own code (ADR-0136), so exit 0 still means the
//! agent finished. The observer is the attached `docker run` — it has the exit code and the two pipes — and that
//! boundary is ADR-0038's; a watcher (`docker events`, a `docker wait` race against `--rm`) would delete it.
//!
//! **`session.log` is the launch line and then the terminal's bytes.** `<data>/sessions/<id>/session.log` is
//! append-only and carries what the helper's process printed — the pty's stream, which is pi's output *and* pi's
//! stderr, because both point at the terminal's slave (ADR-0137) — and, after it, what `docker run` itself said on
//! stderr: Docker's own sentences and the helper's refusals. The row's `status_reason` carries the readable end of it,
//! because a phone shows one line. Spec item 15's "`session.log` holds stderr only" is what keeps a *tool's* output
//! out of it, and it is still true of pi: what pi writes to its stderr is on the terminal. The launch line is written
//! there because "which command did we run" is the first question a failed launch asks and there is no row column for
//! it.
//!
//! **A terminal's tail is a drawing, not text.** An escape sequence, a carriage-return redraw and a full-screen
//! clear are what a TUI's bytes are made of, so the reason is built from what a terminal *showed* — [`visible`] — and
//! never from the raw tail.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use crate::state::db::Database;
use crate::state::events::EventWriter;
use crate::state::sessions::Session;
use crate::state::sessions::state::{Transitioner, Trigger};

/// The reason a clean exit records (spec item 6).
///
/// The same word the trigger carries: a `pi_exit` transition's reason is `pi_exit`, the way an
/// `idle_stop` transition's is `idle_stop`.
pub const PI_EXIT: &str = "pi_exit";

/// How many of the terminal's last non-empty lines a failure puts in the row's `status_reason`.
///
/// Five, because the row is read on a phone and the row is also what a list shows: enough to identify an error and
/// the prompt above it, short enough to stay one paragraph. `session.log` gets all of it that was kept — the reader
/// keeps a bounded tail (`agent::TERMINAL_TAIL`, 64 KiB) of a pipe it drains to the end, so a build log of megabytes
/// cannot fill the data root.
pub const REASON_LINES: usize = 5;

/// Where a session's files live under the data root: `<data>/sessions/<id>` (ADR-0011).
pub const SESSIONS: &str = holosmith_core::container::SESSIONS;

/// The file the launch line and the terminal's bytes are kept in (spec item 15).
pub const LOG_FILE: &str = "session.log";

/// How a container's exit reads, once the expected-stop flag has been consulted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Exit {
    /// The server had recorded that this stop was its own: a policy stopped the container, so the row
    /// already says why (and `stopped` is what it says).
    Expected,
    /// Code 0 and no flag: the agent ended, and nothing was wrong.
    Clean,
    /// Any other exit: the reason is the exit code and the last of what the terminal showed, and the row is `error`.
    Failed {
        /// The code, then the last [`REASON_LINES`] non-empty lines the terminal drew — or a sentence saying the code
        /// and that it drew nothing, and the CLI's own stderr when the terminal never got that far.
        reason: String,
    },
}

/// The classifier: spec item 6's three cases, as one pure function.
///
/// The flag wins over the code, because a stop the server asked for can end in any exit code — a killed process exits
/// `143`, a `docker stop` that timed out exits `137`, and pi flushing its last frame may exit `0`. Reading the code
/// first would call a policy stop a crash.
///
/// `terminal` is the pty's tail and `errors` is `docker run`'s own stderr; the reason is built from the terminal first,
/// because that is where the program's own words are, and from the CLI's only when the terminal drew nothing (a launch
/// that never reached the container).
pub fn classify(expected_stop: bool, code: i32, terminal: &str, errors: &str) -> Exit {
    if expected_stop {
        return Exit::Expected;
    }
    if code == 0 {
        return Exit::Clean;
    }
    Exit::Failed {
        reason: reason(code, terminal, errors),
    }
}

/// The row's reason: the exit code, then the last [`REASON_LINES`] lines the terminal drew.
///
/// The code comes first because it is the fact the terminal cannot tell: a program killed by a signal draws nothing of
/// its own death, and `137` is the whole of what an operator has to act on. Blank lines are dropped — they are what a
/// progress renderer leaves behind — and a program that drew nothing still gets a sentence, because an `error` row with
/// an empty reason is the one shape an operator cannot act on.
fn reason(code: i32, terminal: &str, errors: &str) -> String {
    let drawn = last_lines(&visible(terminal));
    let said = if drawn.is_empty() {
        last_lines(&visible(errors))
    } else {
        drawn
    };
    if said.is_empty() {
        return format!("the container exited {code} and the terminal drew nothing");
    }
    format!("the container exited {code}: {}", said.join("\n"))
}

/// The last [`REASON_LINES`] of `lines`, or nothing when there is nothing to show.
fn last_lines(lines: &[String]) -> Vec<String> {
    let start = lines.len().saturating_sub(REASON_LINES);
    lines[start..].to_vec()
}

/// What a terminal *showed*, line by line, from the bytes it was given.
///
/// Three things are removed, and each one is a way the raw tail misleads:
///
/// * **Escape sequences**, because they are instructions rather than text. A CSI sequence (`ESC [ … final`), an OSC
///   string (`ESC ] … BEL|ST`) and any other escape — its intermediates (`0x20..=0x2F`, so `ESC ( B` is three bytes)
///   and then its final byte — are dropped, and so is every other C0 control character except the line ends.
/// * **A cursor move inside a CSI does not move this line's column.** `ESC[40G` and `ESC[3;1H` are dropped with the
///   rest of their sequence, so text drawn after a jump is *appended* to the text before it: a full-screen program's
///   rows read as one run of words rather than as the screen's layout. Honouring the jump would mean a grid — rows and
///   columns — and this function's subject is one readable line per row a phone shows; the bytes are the log's.
/// * **Redraws**, because a carriage return is a cursor move and nothing more. The line is drawn as a terminal draws it —
///   the next character overwrites the column the cursor is on — so `progress 10%\rprogress 90%` reads `progress 90%`
///   and a redraw that is followed only by a line end keeps what was already there. A pty in its default mode turns the
///   program's `\n` into `\r\n`, and one that ended a line with `\r\n` of its own sends `\r\r\n`; treating a bare `\r`
///   as "erase this line" made every line of a real session's screen vanish and read as "the terminal drew nothing".
/// * **Blank lines and trailing spaces**, because they are what a full-screen program pads with and a reason made of
///   them says nothing.
///
/// What is left is text a phone can show. Nothing here is asked to be reversible: the log keeps the bytes.
fn visible(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line: Vec<char> = Vec::new();
    // Where the next character lands. A carriage return moves it to the first column without erasing anything, which
    // is what a terminal does: text is overwritten only where more text follows.
    let mut column = 0_usize;
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\u{1b}' => match characters.next() {
                // A CSI sequence: parameters and intermediates, then a final byte in `@`..=`~`.
                Some('[') => {
                    for next in characters.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
                // An OSC string: everything up to BEL or ST.
                Some(']') => {
                    let mut previous = '\0';
                    for next in characters.by_ref() {
                        if next == '\u{7}' || (previous == '\u{1b}' && next == '\\') {
                            break;
                        }
                        previous = next;
                    }
                }
                // Any other escape: intermediates (`0x20..=0x2F`) and then one final byte. `ESC ( B` — what
                // xterm-256color's `sgr0` begins with — is three bytes, so stopping at the `(` would leave its `B` in
                // the text, and a session that ran any ncurses program would end a reason with a stray letter.
                Some(first) if (' '..='/').contains(&first) => {
                    for next in characters.by_ref() {
                        if !(' '..='/').contains(&next) {
                            break;
                        }
                    }
                }
                // A final byte with no intermediates (`ESC 7`, `ESC c`): the one character already consumed.
                Some(_) => {}
                None => {}
            },
            '\r' => column = 0,
            '\n' => {
                lines.push(line.iter().collect::<String>());
                line.clear();
                column = 0;
            }
            '\t' => {
                let spaces = 8 - column % 8;
                for _ in 0..spaces {
                    write_at(&mut line, &mut column, ' ');
                }
            }
            control if control.is_control() => {}
            other => write_at(&mut line, &mut column, other),
        }
    }
    lines.push(line.iter().collect::<String>());
    lines
        .into_iter()
        .map(|line| line.trim_end().to_string())
        .filter(|line| !line.trim().is_empty())
        .collect()
}

/// Write `character` at `column` of `line` the way a terminal draws: over whatever is there, or past the end.
fn write_at(line: &mut Vec<char>, column: &mut usize, character: char) {
    if *column < line.len() {
        line[*column] = character;
    } else {
        line.push(character);
    }
    *column += 1;
}

/// The two handles an exit's consequences need: the row, the event log, and where a session's files are.
///
/// `Clone` because its production caller is a task that supervises a container's stdio, and a
/// supervisor is spawned rather than borrowed.
#[derive(Debug, Clone)]
pub struct Exits {
    database: Arc<Mutex<Database>>,
    events: EventWriter,
    log: SessionLog,
}

impl Exits {
    /// The classifier for the machine whose data root is `data_root`.
    pub fn new(
        database: Arc<Mutex<Database>>,
        events: EventWriter,
        data_root: impl Into<PathBuf>,
    ) -> Self {
        Self {
            database,
            events,
            log: SessionLog::new(data_root),
        }
    }

    /// The classifier for the machine whose row database is `database`.
    ///
    /// The data root is the directory the database lives in: `serve` opens `<data>/app.db` and the config
    /// refuses a `data_root` that is not absolute, so the parent *is* the machine's data root (ADR-0011).
    /// That lets the provisioner build this from the two handles it already has instead of every wiring site
    /// learning a third argument — and there is exactly one rule for where a session's files are.
    pub fn for_database(database: Arc<Mutex<Database>>, events: EventWriter) -> Self {
        let data_root = {
            let database = database.lock().unwrap_or_else(PoisonError::into_inner);
            database
                .path()
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."))
        };
        Self::new(database, events, data_root)
    }

    /// Classify how `session`'s container exited, and record what that means.
    ///
    /// The flag is consumed here — read and cleared in one statement — because the answer it gives is
    /// about exactly this exit; a flag left set would call the *next* crash a stop we asked for.
    ///
    /// Every failure is logged and none of them is returned. The session's process has already stopped,
    /// so there is nothing left to fail *at*: the operator needs the row to say what happened, and a row
    /// write that failed is one `warn` line rather than an error that would hide the classification.
    pub async fn record(&self, session: &Session, code: i32, terminal: &str, errors: &str) {
        let expected = self.take_flag(&session.id);
        self.append_log(&session.id, terminal);
        self.append_log(&session.id, errors);
        match classify(expected, code, terminal, errors) {
            Exit::Expected => tracing::debug!(
                target: "holosmith::exit",
                session = %session.id,
                code,
                "the container exited after the stop the server asked for"
            ),
            Exit::Clean => {
                self.transition(&session.id, Trigger::PiExit, Some(PI_EXIT))
                    .await;
            }
            Exit::Failed { reason } => {
                tracing::warn!(
                    target: "holosmith::exit",
                    session = %session.id,
                    code,
                    %reason,
                    "the container exited unexpectedly"
                );
                // `UnexpectedExit` is the table's row for "the container exited on its own"
                // (`starting|idle|running -> error`), and the reason is what it printed.
                self.transition(&session.id, Trigger::UnexpectedExit, Some(&reason))
                    .await;
            }
        }
    }

    /// Consume the expected-stop flag. A read that fails, and a row that is gone, both answer `false`:
    /// without the flag the exit is classified on its own merits, which is the loud direction (`error`
    /// rather than `stopped`) and the one an operator can still act on.
    fn take_flag(&self, session_id: &str) -> bool {
        let database = self.database.lock().unwrap_or_else(PoisonError::into_inner);
        match database.sessions().take_expected_stop(session_id) {
            Ok(flag) => flag,
            Err(error) => {
                tracing::warn!(
                    target: "holosmith::exit",
                    session = %session_id,
                    %error,
                    "the expected-stop flag could not be read; the exit is classified as unexpected"
                );
                false
            }
        }
    }

    /// Append `text` to the session's log, ending it with a newline if it has none.
    ///
    /// The directory is made on the first write, because a session that dies early may never have had one
    /// A failure to write is a `warn` and
    /// nothing more: the row's reason is the durable half of this, and the log is the complete one.
    fn append_log(&self, session_id: &str, text: &str) {
        self.log.append(session_id, text);
    }

    /// One state change through the one function that writes states (ADR-0016), with a failure logged:
    /// the row is what happened, and the event is the report of it.
    async fn transition(&self, session_id: &str, trigger: Trigger, reason: Option<&str>) {
        Transitioner::new(Arc::clone(&self.database), self.events.clone())
            .apply_logged(session_id, trigger, reason)
            .await;
    }
}

/// The session's log file as one value: `<data>/sessions/<id>/session.log`, append-only.
///
/// Lifted out of [`Exits`] when needed to write into it from somewhere that must not write a row:
/// a backend may not touch the database (ADR-0019), but the *file* is the terminal's bytes and the launch line the
/// backend is the only thing that could describe. Two callers, one writer, and the path guard in one place.
#[derive(Debug, Clone)]
pub struct SessionLog {
    data_root: PathBuf,
}

impl SessionLog {
    /// The log of the machine whose data root is `data_root`.
    pub fn new(data_root: impl Into<PathBuf>) -> Self {
        Self {
            data_root: data_root.into(),
        }
    }

    /// `<data>/sessions/<id>/session.log`.
    pub fn path(&self, session_id: &str) -> PathBuf {
        session_dir(&self.data_root, session_id).join(LOG_FILE)
    }

    /// Append `text` to the session's log, ending it with a newline if it does not have one.
    ///
    /// A failure is a `warn`: a log that could not be written is a diagnosability problem, never a reason
    /// to fail the thing that was being logged.
    pub fn append(&self, session_id: &str, text: &str) {
        if text.is_empty() {
            return;
        }
        // A guard, not a rule about ids: this is the one place in the crate that turns a string into a path
        // component, and a future caller with an id from somewhere other than a row must not be able to
        // write outside `<data>/sessions/`. Every id today is the repository's 16 lowercase hex (ADR-0011).
        if !is_path_segment(session_id) {
            tracing::warn!(
                target: "holosmith::exit",
                session = %session_id,
                "the session id is not a path segment, so nothing was logged"
            );
            return;
        }
        let path = self.path(session_id);
        let written = (|| -> std::io::Result<()> {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)?;
            file.write_all(text.as_bytes())?;
            if !text.ends_with('\n') {
                file.write_all(b"\n")?;
            }
            Ok(())
        })();
        if let Err(error) = written {
            tracing::warn!(
                target: "holosmith::exit",
                session = %session_id,
                path = %path.display(),
                %error,
                "the session log could not be written"
            );
        }
    }
}

/// `<data_root>/sessions/<id>`: where a session's own files live.
///
/// `session_id` is a row's id — the repository's 16 lowercase hex (ADR-0011) — and nothing here checks it:
/// a caller that hands this an id from somewhere else has to make it a path segment itself, which is what
/// [`Exits`]'s writer refuses to do (see `append_log`).
pub fn session_dir(data_root: &Path, session_id: &str) -> PathBuf {
    holosmith_core::container::session_dir(data_root, session_id)
}

/// Whether `text` can be one path component: no separators, no `.`/`..`, nothing that a filesystem reads as
/// more than a name. A guard against writing outside a session's directory, not a second spelling of what
/// an id is. `crate::tool` asks the same question of a tool id and reuses this rather than restating it.
pub(crate) fn is_path_segment(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '-' || character == '_'
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_the_server_asked_for_is_expected_whatever_the_code() {
        // The three codes a policy stop actually produces: a clean flush, SIGTERM's `143` and
        // `docker stop`'s kill after its timeout.
        for code in [0, 143, 137] {
            assert_eq!(
                classify(true, code, "anything", ""),
                Exit::Expected,
                "{code}"
            );
        }
    }

    #[test]
    fn a_clean_exit_without_the_flag_is_the_agent_finishing() {
        assert_eq!(classify(false, 0, "", ""), Exit::Clean);
        // Whatever it drew while working is not a reason: the session did not fail.
        assert_eq!(classify(false, 0, "warning: slow\n", ""), Exit::Clean);
    }

    #[test]
    fn any_other_exit_is_the_code_and_the_last_lines_the_terminal_drew() {
        let terminal = (1..=9)
            .map(|n| format!("line {n}"))
            .collect::<Vec<String>>()
            .join("\n");
        let Exit::Failed { reason } = classify(false, 3, &terminal, "") else {
            panic!("a non-zero code without the flag is a failure");
        };
        assert_eq!(
            reason,
            format!(
                "the container exited 3: {}",
                ["line 5", "line 6", "line 7", "line 8", "line 9"].join("\n")
            ),
            "the reason is the code and the last {REASON_LINES} lines, in order"
        );
    }

    #[test]
    fn an_escape_sequence_and_a_redraw_are_not_what_the_operator_saw() {
        // A pty's tail is a drawing: the cursor moves, the screen is cleared, colours are switched on and a progress
        // line overwrites itself. What the row must carry is the text, and the redraw's *last* state.
        let terminal = "\u{1b}[2J\u{1b}[H\u{1b}[31mthe provider refused\u{1b}[0m\nprogress 10%\rprogress 90%\n";
        let Exit::Failed { reason } = classify(false, 2, terminal, "") else {
            panic!("a non-zero code without the flag is a failure");
        };
        assert_eq!(
            reason,
            "the container exited 2: the provider refused\nprogress 90%"
        );
        assert!(!reason.contains('\u{1b}'), "{reason:?}");
    }

    #[test]
    fn a_three_byte_escape_leaves_no_letter_behind() {
        // `sgr0` in xterm-256color is `\E(B\E[m`: the `(B` is an intermediate plus a final byte, not two characters
        // to drop one of. A session that ran `less`, `git` or `top` ends its screen with one, so a reason built from
        // that tail must not carry the `B`.
        let terminal = "\u{1b}(B\u{1b}[mthe tool finished\u{1b}(B\n";
        assert_eq!(visible(terminal), vec!["the tool finished"]);
        assert!(
            !visible(terminal).join("").contains('B'),
            "an intermediate byte survived the escape"
        );
    }

    #[test]
    fn a_cursor_jump_appends_rather_than_reproducing_the_screen() {
        // The documented rule: a CSI that moves the cursor is dropped whole and the column does not move, so the words
        // after a jump follow the words before it. A grid would reproduce the screen; this builds one line per row,
        // which is what a phone shows and what the log's bytes are not asked to be.
        let terminal = "the\u{1b}[3;1Herror\n";
        assert_eq!(visible(terminal), vec!["theerror"]);
    }

    #[test]
    fn a_pty_line_end_is_crlf_and_a_bare_carriage_return_still_redraws() {
        // A pty in raw mode writes `\r\n` at the end of a line, so that pair is one ending and keeps its text; a bare
        // `\r` is the redraw and keeps only what followed it. Measured on a real session's terminal: reading the first
        // as an overwrite made every line erase itself, and a screen of text became "the terminal drew nothing".
        // The `\r\r\n` is what a program that ended its own line with `\r\n` leaves behind: a pty turns the `\n` into
        // `\r\n`, so the line arrives with two carriage returns — and it still reads as its text.
        let terminal = "first line\r\nprogress 10%\rprogress 90%\r\r\ndrawn once\r\r\n";
        assert_eq!(
            visible(terminal),
            vec!["first line", "progress 90%", "drawn once"]
        );
    }

    #[test]
    fn an_exit_with_nothing_to_show_still_says_what_happened() {
        // A reason of `""` is the one shape a phone cannot act on, and blank lines are not content.
        for terminal in ["", "\n", "  \n\t\n", "\u{1b}[2J\u{1b}[H"] {
            let Exit::Failed { reason } = classify(false, 1, terminal, "") else {
                panic!("a non-zero code without the flag is a failure");
            };
            assert_eq!(
                reason, "the container exited 1 and the terminal drew nothing",
                "{terminal:?}"
            );
        }
    }

    #[test]
    fn a_launch_that_never_reached_the_terminal_says_what_the_cli_said() {
        // The two streams are different facts: Docker's own sentence ("no such image") arrives on the CLI's stderr and
        // the terminal drew nothing at all, so that sentence is the reason.
        let Exit::Failed { reason } = classify(
            false,
            125,
            "",
            "docker: Error response from daemon: No such image: hs-project:abc.\n",
        ) else {
            panic!("a non-zero code without the flag is a failure");
        };
        assert_eq!(
            reason,
            "the container exited 125: docker: Error response from daemon: No such image: hs-project:abc."
        );
    }

    #[test]
    fn the_flag_cleared_after_a_stop_no_longer_excuses_the_next_exit() {
        // The flag is consumed by the classification (`Exits::record`), so the same code means different
        // things before and after: this is the pure half of "the flag is taken once".
        assert_eq!(classify(true, 0, "boom", ""), Exit::Expected);
        assert_eq!(classify(false, 0, "boom", ""), Exit::Clean);
        assert!(matches!(
            classify(false, 1, "boom", ""),
            Exit::Failed { .. }
        ));
    }

    #[test]
    fn only_a_bare_name_can_be_a_sessions_path_component() {
        // The ids the repository makes pass; anything that could escape `<data>/sessions/` does not.
        assert!(is_path_segment("0123456789abcdef"));
        for text in ["", ".", "..", "../..", "a/b", "/etc/passwd", "a b", "a\0b"] {
            assert!(
                !is_path_segment(text),
                "{text:?} must not be a path segment"
            );
        }
    }

    #[test]
    fn a_sessions_files_live_under_the_data_root() {
        assert_eq!(
            session_dir(Path::new("/var/lib/holosmith"), "0123456789abcdef"),
            Path::new("/var/lib/holosmith/sessions/0123456789abcdef")
        );
    }
}
