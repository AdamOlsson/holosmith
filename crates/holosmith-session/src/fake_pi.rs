//! The fake pi: a container's `pi` that draws one line on its terminal and quits (spec item 10 step 2).
//!
//! A session's container runs the helper with pi on the terminal it owns (ADR-0137), and what a promotion can check
//! there is the launch, the terminal's bytes and the exit — so this fake is a program that draws one line and exits,
//! which is what the smoke image's wrapper names with [`TERMINAL_FLAG`].
//!
//! **The RPC replay is gone.** It spoke pi's side of the record protocol over two pipes and printed a recorded turn,
//! which was the only automated driver this build's record mapping ever had; with the mapping retired there is nothing
//! to replay through and no caller left (ADR-0147). What the fake's terminal behaviour measures is untouched: the
//! launch, the bytes and the exit classification are the smoke run's subject.
//!
//! `--version` is answered by the caller (`commands::container`): the image's `pi` is this binary, so asking it which
//! pi it runs gets [`holosmith_core::pins::pi_version`], and the check stays *measured* through the real launch path instead of
//! being skipped in the smoke run.

use std::io::{self, Write};

/// The flag that names the fake's **terminal** behaviour.
///
/// It is accepted and ignored like pi's other flags: the fake always draws on its terminal, so it behaves the same
/// under a promotion as under the tests and nothing here asks the kernel. The smoke image's wrapper says what it wants
/// with this word; it does not branch on it.
pub const TERMINAL_FLAG: &str = "--terminal";

/// The line the fake draws when it is asked to be a program on a terminal.
///
/// Visible text and a real cursor/screen sequence, because a test that only saw the text would not know a terminal was
/// in the middle of it. It names the run it belongs to, so an assertion can find it in `session.log` among the
/// launch line and whatever `docker run` said.
pub const TERMINAL_LINE: &str = "holosmith smoke: the fake pi drew this on its terminal";

/// Draw [`TERMINAL_LINE`] the way a full-screen program draws — clear the screen, home the cursor, write, flush — and
/// answer how many bytes were written.
///
/// **This is a program that ran and exited**, not a program that kept running: the smoke run's subject is the launch,
/// the terminal's bytes and the exit's classification (ADR-0137), so the fake draws once and quits with pi's clean
/// status. Nothing waits for input: what types into a terminal is a pane (ADR-0138), and this fake draws and goes.
pub fn draw_on_terminal<W: Write>(mut out: W) -> io::Result<usize> {
    let drawn = format!("\u{1b}[2J\u{1b}[H{TERMINAL_LINE}\r\n");
    out.write_all(drawn.as_bytes())?;
    out.flush()?;
    Ok(drawn.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_terminal_line_is_drawn_behind_a_screen_clear_and_a_cursor_home() {
        // The one thing this fake still does: a program that ran on a terminal, so the bytes a pane's replay
        // reads back are a drawn screen and not a bare sentence.
        let mut out = Vec::new();
        let written = draw_on_terminal(&mut out).expect("the draw answers");
        let drawn = String::from_utf8(out).expect("UTF-8");
        assert_eq!(written, drawn.len());
        assert!(
            drawn.starts_with("\u{1b}[2J\u{1b}[H"),
            "the screen was not cleared and the cursor not homed: {drawn:?}"
        );
        assert!(drawn.contains(TERMINAL_LINE), "{drawn:?}");
        assert!(drawn.ends_with("\r\n"), "{drawn:?}");
    }
}
