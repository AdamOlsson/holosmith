//! The session helper role's binary: the pty helper, the fake pi, `session-init` and the Docker CLI shim.

use std::ffi::OsString;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

use holosmith_core::identity;
use holosmith_session::commands;

#[derive(Debug, Parser)]
#[command(name = "holosmith-session", about = "Run a Holosmith session helper")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Debug, Subcommand)]
enum Cmd {
    /// Own a terminal in a session's container, run one program on it, and carry the frames to it.
    Pty {
        /// The frame protocol's version.
        #[arg(long, value_name = "N")]
        protocol: u32,
        /// The program to run on the terminal, after `--`.
        #[arg(
            trailing_var_arg = true,
            allow_hyphen_values = true,
            value_name = "PROGRAM"
        )]
        command: Vec<OsString>,
    },
    /// Container helpers, used inside a session's container.
    Container {
        #[command(subcommand)]
        action: ContainerAction,
    },
}

#[derive(Debug, Subcommand)]
enum ContainerAction {
    /// Be pi, for the smoke run: draw one line on a terminal.
    FakePi {
        /// pi's own flags, accepted and ignored; `--version` is the one that is read.
        #[arg(
            trailing_var_arg = true,
            allow_hyphen_values = true,
            value_name = "PI_ARGS"
        )]
        pi_args: Vec<String>,
    },
}

fn main() -> ExitCode {
    let arguments: Vec<OsString> = std::env::args_os().collect();
    if let Some(answer) = commands::dispatch_before_parse(&arguments) {
        return answer;
    }
    if let Some(refusal) = identity::root_gate("holosmith-session") {
        eprintln!("{refusal}");
        return ExitCode::FAILURE;
    }
    match Cli::parse().cmd {
        Cmd::Pty { protocol, command } => commands::run_pty(protocol, &command),
        Cmd::Container {
            action: ContainerAction::FakePi { pi_args },
        } => commands::run_fake_pi(&pi_args),
    }
}
