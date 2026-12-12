//! The container helpers: the modes of this binary that run *inside* a session's container.

use std::process::ExitCode;

use crate::fake_pi;

/// `holosmith container fake-pi`: be pi for the smoke run (spec item 10 step 2).
///
/// `--version` is the pinned pi version, because `agent::version_of` asks the image's `pi` which release it is and the
/// smoke image's `pi` is this binary — answering the pin makes that check *measured* through the real launch path
/// instead of skipped. Every other argument is pi's and is ignored.
///
/// **One behaviour, and the flag only says so.** A session's container runs the fake on a terminal the helper owns, and
/// what the smoke run measures there is the launch, the terminal's bytes and the exit
/// ([`fake_pi::draw_on_terminal`]); [`fake_pi::TERMINAL_FLAG`] is the smoke image's wrapper's, so the choice is the
/// caller's rather than the kernel's. The RPC replay the fake used to speak has no caller: with no record mapping there
/// is nothing to replay through (ADR-0147), so a run without the flag draws the same line and exits.
pub fn run_fake_pi(pi_args: &[String]) -> ExitCode {
    if pi_args
        .iter()
        .any(|argument| argument == crate::agent::VERSION_ARGUMENT)
    {
        println!("{}", crate::pins::pi_version());
        return ExitCode::SUCCESS;
    }
    let stdout = std::io::stdout();
    if pi_args
        .iter()
        .any(|argument| argument == fake_pi::TERMINAL_FLAG)
    {
        return match fake_pi::draw_on_terminal(stdout.lock()) {
            Ok(_) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("holosmith: container fake-pi: {error}");
                ExitCode::FAILURE
            }
        };
    }
    match fake_pi::draw_on_terminal(stdout.lock()) {
        Ok(_) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("holosmith: container fake-pi: {error}");
            ExitCode::FAILURE
        }
    }
}
