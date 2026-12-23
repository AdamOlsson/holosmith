use std::process::ExitCode;

use clap::Parser;

use holosmith_cli::cli::{Cli, Cmd, ContainerAction, ProxyAction};
use holosmith_cli::commands;
use holosmith_cli::identity;

fn main() -> ExitCode {
    // The container-helper entry points (`session-init`, `docker-shim`, or a `docker` argv0 through a symlink) are
    // mounted inside a session's container and dispatch before clap or the root refusal reads a verb.
    let arguments: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if let Some(answer) = holosmith_session::commands::dispatch_before_parse(&arguments) {
        return answer;
    }
    // Before `Cli::parse`, so no verb and no flag can be read first: uid 0 is refused whatever was typed, which is
    // what keeps a verb from acquiring an exemption (ADR-0090). The one exemption is the terminal's helper, and it is
    // read from the command line's first word rather than from a parsed verb — [`identity::root_refusal`] — because
    // the helper runs inside a session's container as the data root's owner, which may legitimately be uid 0, and it
    // must be able to start before anything else is parsed.
    if let Some(refusal) = identity::root_gate("holosmith") {
        eprintln!("{refusal}");
        return ExitCode::FAILURE;
    }
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Version { json } => commands::version::run(json),
        Cmd::Config { action } => commands::config::run(action, cli.config),
        Cmd::Proxy { which } => match which {
            ProxyAction::Egress { listen, allow } => {
                commands::proxy::run(commands::proxy::ProxyArgs {
                    listen,
                    allow,
                    config: cli.config,
                })
            }
            ProxyAction::Key { listen, keys } => {
                commands::proxy::run_key(commands::proxy::KeyedProxyArgs {
                    listen,
                    keys,
                    config: cli.config,
                })
            }
            ProxyAction::Mcp { listen, keys } => {
                commands::proxy::run_mcp(commands::proxy::KeyedProxyArgs {
                    listen,
                    keys,
                    config: cli.config,
                })
            }
            ProxyAction::Pinned { listen, allow_host } => {
                commands::proxy::run_pinned(commands::proxy::PinnedArgs {
                    listen,
                    allow: allow_host,
                })
            }
            ProxyAction::Tls => {
                commands::proxy::run_tls(commands::proxy::TlsArgs { config: cli.config })
            }
        },
        Cmd::Key { action } => commands::key::run(action, cli.config),
        Cmd::Doctor { full, .. } => commands::doctor::run(commands::doctor::DoctorArgs {
            config: cli.config,
            depth: if full {
                holosmith_cli::doctor::Depth::Full
            } else {
                holosmith_cli::doctor::Depth::Quick
            },
        }),
        Cmd::Container { action } => match action {
            ContainerAction::FakePi { pi_args } => commands::container::run_fake_pi(&pi_args),
        },
        Cmd::Pty { protocol, command } => commands::pty::run(protocol, &command),
        Cmd::Drain { wait, admin_dir } => {
            commands::drain::run(commands::drain::DrainArgs { wait, admin_dir })
        }
        Cmd::Image { action } => commands::image::run(action, cli.config),
        Cmd::Project { action } => commands::project::run(action, cli.config),
    }
}
