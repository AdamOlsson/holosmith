//! `holosmith-updater`: apply one update from the deployment checkout's local `master`.

use std::process::ExitCode;

use holosmith_updater::{Settings, Status, apply, cli, parse_args};

fn main() -> ExitCode {
    let options = match parse_args(std::env::args_os().skip(1)) {
        Ok(options) => options,
        Err(reason) => {
            eprintln!("holosmith-updater: {reason}");
            eprintln!("{}", cli::USAGE);
            return ExitCode::from(2);
        }
    };
    let settings =
        match Settings::from_process(options.deploy_root, options.update_dir, options.config) {
            Ok(settings) => settings,
            Err(reason) => {
                eprintln!("holosmith-updater: {reason}");
                return ExitCode::from(1);
            }
        };
    match apply(&settings) {
        Ok(Status::Succeeded) => ExitCode::SUCCESS,
        Ok(Status::Running | Status::Failed | Status::RolledBack) => ExitCode::from(1),
        Err(reason) => {
            eprintln!("holosmith-updater: {reason}");
            ExitCode::from(1)
        }
    }
}
