//! `holosmith doctor`: the machine's fitness, printed (spec item 10 §1 and §7).
//!
//! The command is thin on purpose: it reads the config the other commands read (so `--config` means the same
//! thing everywhere and a file with a problem is a refusal before any check runs), asks [`crate::doctor`] for the
//! report, prints it and answers with the exit code. Everything an operator has to act on is in the lines
//! themselves — that is the acceptance's "one actionable line per failure" — so nothing here reformats them.
//!
//! `--deploy` is the same list read the way an install reads it ([`crate::doctor::deploy`]): the exit code answers the
//! findings an install cannot repair, and one line names the failures it repairs later in its own run. It implies
//! `--quick`, which is already the default when neither depth flag is given, and clap refuses it with `--full`, whose
//! whole point is the machine *after* a start.
//!
//! `--root DIR` is `server deploy --root`'s tree: the four install paths `doctor` reads — the config the
//! deploy wrote, the admin socket, the release tree and the unit — are built under `DIR` exactly as the deploy's
//! step 1 builds them, so a tree an unprivileged run installed can be examined without root and a check cannot
//! compare it against the machine's own `/etc` and `/opt` (one check later).

use std::path::PathBuf;
use std::process::ExitCode;

use crate::config::{Config, LoadError};
use crate::docker::Docker;
use crate::doctor::{self, Depth};
use crate::paths::Root;

/// What the command line asked for: the config file every command reads, how deep to look, whether to read the list
/// as an install does, and which install tree.
#[derive(Debug)]
pub struct DoctorArgs {
    pub config: Option<PathBuf>,
    pub depth: Depth,
    /// `--deploy`: read the quick list the way an install reads it, exit code included.
    pub deploy: bool,
    /// The install tree to examine; `None` is the machine's own paths.
    pub root: Option<PathBuf>,
}

pub fn run(args: DoctorArgs) -> ExitCode {
    let loaded = match Config::load(args.config.clone()) {
        Ok(loaded) => loaded,
        Err(LoadError::Invalid(problems)) => {
            eprint!("{problems}");
            return ExitCode::FAILURE;
        }
        Err(error) => {
            eprintln!("holosmith: doctor: {error}");
            return ExitCode::FAILURE;
        }
    };
    let root = Root::resolve(args.root, args.config.clone());
    let config = root.config(&loaded.config);
    // The install tree's three paths are the root's and the config's, which is the one thing `--root` and
    // `--config` change: on a machine the rest of `Tools::default` is what it has, and under a tree these are the
    // files the deploy wrote. `release_root` is the **root**, not `<root>/releases`: `Release::at` takes what
    // `releases/` and `current` hang off.
    let tools = doctor::Tools {
        config_path: root.config_file(),
        release_root: root.path().to_path_buf(),
        unit_path: root.unit(),
        ..doctor::Tools::default()
    };
    // The daemon is only asked about by `--full`, and constructing the handle is what names the socket: a machine
    // without one still prints its whole quick list.
    let machine = Docker::new(config.docker_host.clone());
    if args.deploy {
        // One list, one reading, one exit code: the same value the deploy's preflight phase reads, so a script and the
        // deploy cannot disagree about whether this machine can be installed onto.
        let read = doctor::deploy(&config, &tools, &machine);
        print!("{}", read.render());
        return if read.refused().is_some() {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        };
    }
    let report = doctor::run(&config, args.depth, &tools, &machine);
    print!("{}", report.render());
    if report.failed() {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
