//! The session helper's commands: the pty helper, the fake pi, the inner-daemon init and the Docker CLI shim.

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::ExitCode;

use crate::fake_pi;
use crate::init;
use crate::pty;
use crate::shim;

/// `holosmith pty` / `holosmith-session pty`: own a terminal, run one program on it.
pub fn run_pty(protocol: u32, command: &[OsString]) -> ExitCode {
    pty::run(protocol, command)
}

/// `holosmith container fake-pi` / `holosmith-session container fake-pi`: be pi for the smoke run.
///
/// `--version` is the one argument that changes the answer. Every other pi argument, `--terminal` included, is
/// accepted and ignored: the fake always draws on its terminal, so the wrapper's word names the behaviour rather
/// than selecting it.
pub fn run_fake_pi(pi_args: &[String]) -> ExitCode {
    if pi_args
        .iter()
        .any(|argument| argument == holosmith_core::pins::VERSION_ARGUMENT)
    {
        println!("{}", holosmith_core::pins::pi_version());
        return ExitCode::SUCCESS;
    }
    let stdout = std::io::stdout();
    match fake_pi::draw_on_terminal(stdout.lock()) {
        Ok(_) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("holosmith: container fake-pi: {error}");
            ExitCode::FAILURE
        }
    }
}

/// `holosmith-session docker-shim ...`: wrap the image's Docker CLI and default `run`/`create`/`exec` to the session
/// uid.
pub fn run_docker_shim(arguments: &[OsString]) -> ExitCode {
    shim::run(strip_separator(arguments))
}

fn strip_separator(arguments: &[OsString]) -> &[OsString] {
    match arguments.first() {
        Some(first) if first == OsStr::new("--") => &arguments[1..],
        _ => arguments,
    }
}

fn program_name(arguments: &[OsString]) -> String {
    arguments
        .first()
        .and_then(|argument| Path::new(argument).file_name())
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("holosmith-session")
        .to_string()
}

/// The container-helper entry points a process may be started as before clap parses anything: a `docker` argv0, the
/// `docker-shim` subcommand, or `session-init`. Returning `Some` means this process has already answered.
pub fn dispatch_before_parse(arguments: &[OsString]) -> Option<ExitCode> {
    let program = arguments.first().map(Path::new);
    if let Some(program) = program
        && shim::is_docker_argv0(program)
    {
        return Some(shim::run(strip_separator(&arguments[1..])));
    }
    match arguments.get(1).map(OsString::as_os_str) {
        Some(first) if first == OsStr::new(shim::SHIM_SUBCOMMAND) => {
            Some(shim::run(strip_separator(&arguments[2..])))
        }
        Some(first) if first == OsStr::new("session-init") => {
            if arguments
                .get(2)
                .is_some_and(|word| word == "-h" || word == "--help")
            {
                let program = program_name(arguments);
                println!(
                    "Usage: {program} session-init -- <pty/pi command>\n\nStarts the inner Docker daemon, makes its socket accessible to the worktree uid, then execs the command as that uid."
                );
                Some(ExitCode::SUCCESS)
            } else {
                Some(init::run(strip_separator(&arguments[2..])))
            }
        }
        _ => None,
    }
}
