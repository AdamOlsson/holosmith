//! `holosmith pty`: the terminal's helper, run as a session container's main process.
//!
//! The work is [`crate::pty`]'s, and it is there rather than here because it is the crate's one module of system
//! calls: this file is the command-line side of it, with no `unsafe` of its own. What the two arguments are is the CLI's
//! doc comment; what the helper does is the module's.

use std::ffi::OsString;
use std::process::ExitCode;

use crate::pty;

/// Run `command` on a terminal the helper allocates, and exit as it did.
pub fn run(protocol: u32, command: &[OsString]) -> ExitCode {
    pty::run(protocol, command)
}
