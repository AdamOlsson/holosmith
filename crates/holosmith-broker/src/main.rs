//! Broker role: serve the semantic broker interface on this machine's Unix socket.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use holosmith_broker::docker::HostDocker;
use holosmith_broker::healthcheck::{self, HEALTHCHECK_TIMEOUT};
use holosmith_broker::server;
use holosmith_broker::settings::{sibling_artifact, stage_session_helper};
use holosmith_broker::{Broker, Settings};
use holosmith_core::config::{self, Config};

fn main() -> ExitCode {
    let mut config_path: Option<PathBuf> = None;
    let mut data_dir: Option<PathBuf> = None;
    let mut socket_path: Option<PathBuf> = None;
    let mut helper_path: Option<PathBuf> = None;
    let mut product_binary: Option<PathBuf> = None;
    let mut healthcheck = false;
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--config" => match arguments.next() {
                Some(value) => config_path = Some(PathBuf::from(value)),
                None => {
                    eprintln!("holosmith-broker: --config needs a path");
                    return ExitCode::from(2);
                }
            },
            "--data-dir" => match arguments.next() {
                Some(value) => data_dir = Some(PathBuf::from(value)),
                None => {
                    eprintln!("holosmith-broker: --data-dir needs a path");
                    return ExitCode::from(2);
                }
            },
            "--socket" => match arguments.next() {
                Some(value) => socket_path = Some(PathBuf::from(value)),
                None => {
                    eprintln!("holosmith-broker: --socket needs a path");
                    return ExitCode::from(2);
                }
            },
            "--helper" => match arguments.next() {
                Some(value) => helper_path = Some(PathBuf::from(value)),
                None => {
                    eprintln!("holosmith-broker: --helper needs a path");
                    return ExitCode::from(2);
                }
            },
            "--product-binary" => match arguments.next() {
                Some(value) => product_binary = Some(PathBuf::from(value)),
                None => {
                    eprintln!("holosmith-broker: --product-binary needs a path");
                    return ExitCode::from(2);
                }
            },
            "--healthcheck" => healthcheck = true,
            other => {
                eprintln!("holosmith-broker: unknown argument {other}");
                return ExitCode::from(2);
            }
        }
    }
    let loaded = match Config::load(config_path) {
        Ok(loaded) => loaded,
        Err(error) => {
            eprintln!("holosmith-broker: {error}");
            return ExitCode::from(1);
        }
    };
    let mut config = loaded.config;
    if data_dir.is_some() {
        config.apply_overrides(&holosmith_core::config::Overrides {
            port: None,
            data_root: data_dir,
        });
        let problems = config.override_problems();
        if !problems.is_empty() {
            for problem in problems {
                eprintln!("holosmith-broker: {problem}");
            }
            return ExitCode::from(1);
        }
    }
    let socket =
        socket_path.unwrap_or_else(|| config::admin_dir(&config.data_root).join("broker.sock"));
    if healthcheck {
        return match healthcheck::check(&socket, HEALTHCHECK_TIMEOUT) {
            Ok(()) => ExitCode::SUCCESS,
            Err(sentence) => {
                eprintln!("holosmith-broker: healthcheck: {sentence}");
                ExitCode::from(1)
            }
        };
    }
    let deployment_mount = Path::new(holosmith_broker::policy::update::DEPLOYMENT_MOUNT);
    let deployment_root = std::env::var_os("HOLOSMITH_DEPLOYMENT_ROOT");
    let home = std::env::var_os("HOME");
    let deployment_checkout = if deployment_mount.is_dir() {
        deployment_mount.to_path_buf()
    } else {
        deployment_root
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(|| deployment_mount.to_path_buf())
    };
    let update = match holosmith_broker::policy::update::update_environment(
        deployment_root.as_deref(),
        home.as_deref(),
        &deployment_checkout,
    ) {
        Ok(update) => update,
        Err(sentence) => {
            eprintln!("holosmith-broker: {sentence}");
            return ExitCode::from(1);
        }
    };
    let exe = match std::env::current_exe() {
        Ok(path) => path,
        Err(error) => {
            eprintln!(
                "holosmith-broker: this process's own path could not be read ({error}), so the sibling \
                 binaries cannot be found"
            );
            return ExitCode::from(1);
        }
    };
    let resolve = |explicit: Option<PathBuf>, flag: &str| -> Result<PathBuf, String> {
        match explicit {
            Some(path) => {
                if path.is_file() {
                    Ok(path)
                } else {
                    Err(format!(
                        "{flag} names {}, which is not a file",
                        path.display()
                    ))
                }
            }
            None => sibling_artifact(&exe, "holosmith"),
        }
    };
    let helper = match resolve(helper_path, "--helper") {
        Ok(path) => path,
        Err(sentence) => {
            eprintln!("holosmith-broker: the session helper could not be resolved: {sentence}");
            return ExitCode::from(1);
        }
    };
    let staged_helper = match stage_session_helper(&config.data_root, &helper) {
        Ok(path) => path,
        Err(sentence) => {
            eprintln!("holosmith-broker: the session helper could not be staged: {sentence}");
            return ExitCode::from(1);
        }
    };
    let product = match resolve(product_binary, "--product-binary") {
        Ok(path) => path,
        Err(sentence) => {
            eprintln!(
                "holosmith-broker: the product-image binary could not be resolved: {sentence}"
            );
            return ExitCode::from(1);
        }
    };
    let docker_host = config.docker_host.clone();
    let settings = Settings::new(config, staged_helper)
        .with_product_binary(product)
        .with_update_environment(update.deployment_root, update.home);
    let broker = Arc::new(Broker::new(
        settings,
        Arc::new(HostDocker::new(docker_host)),
    ));
    match server::serve(&socket, broker) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!(
                "holosmith-broker: the listener at {} could not run ({error})",
                socket.display()
            );
            ExitCode::from(1)
        }
    }
}
