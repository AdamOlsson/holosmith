//! The controller role's binary: run the control listener with the machine's config.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;

use holosmith_controller::commands::serve::{ServeArgs, healthcheck, run};
use holosmith_controller::config::Overrides;
use holosmith_controller::identity;
use holosmith_controller::runtime::Backend;

#[derive(Debug, Parser)]
#[command(name = "holosmith-controller", about = "Run the Holosmith controller")]
struct Cli {
    /// Path to the config file (default: /var/lib/holosmith/config.toml).
    #[arg(long, global = true, value_name = "PATH")]
    config: Option<PathBuf>,

    /// Port for the control listener; the control origin's port follows it.
    #[arg(long, value_name = "PORT")]
    port: Option<u16>,

    /// Data root for this run, instead of the one in the config file.
    #[arg(long, value_name = "PATH")]
    data_dir: Option<PathBuf>,

    /// Directory the admin socket (`holosmith drain`) lives in, instead of `/var/lib/holosmith/data/run`.
    #[arg(long, value_name = "PATH")]
    admin_dir: Option<PathBuf>,

    /// Which backend runs sessions.
    #[arg(long, value_enum, value_name = "BACKEND")]
    backend: Option<Backend>,

    /// Probe `/api/health` through the loaded config and exit 0 or 1, without binding a listener or opening the
    /// database.
    #[arg(long)]
    healthcheck: bool,
}

fn main() -> ExitCode {
    if let Some(refusal) = identity::root_gate("holosmith-controller") {
        eprintln!("{refusal}");
        return ExitCode::FAILURE;
    }
    let cli = Cli::parse();
    let overrides = Overrides {
        port: cli.port,
        data_root: cli.data_dir,
    };
    if cli.healthcheck {
        return healthcheck(cli.config, &overrides);
    }
    run(ServeArgs {
        config: cli.config,
        overrides,
        admin_dir: cli.admin_dir,
        backend: cli.backend,
    })
}
