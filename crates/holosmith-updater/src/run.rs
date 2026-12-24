//! The ordered update run: resolve local master, export scratch trees, build and replace the stack, and roll back to
//! the recorded previous commit when the new stack does not come up healthy.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use crate::config::ComposeOverlay;
use crate::docker;
use crate::git;
use crate::log;
use crate::paths::{
    DEFAULT_CONFIG, DEFAULT_DEPLOY_ROOT, DEFAULT_UPDATE_DIR, NEW_TREE, ROLLBACK_TREE, ScratchGuard,
};
use crate::report::{self, Conclusion, Deployment, Report, Status};

/// Where the updater reads the deployment checkout, where it writes its report/state/log, and the operator environment
/// propagated to child commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub deploy_root: PathBuf,
    pub update_dir: PathBuf,
    pub config: PathBuf,
    pub home: OsString,
    pub pwd: OsString,
}

impl Settings {
    /// Build settings with both paths absolutized, so every child command and archive path agrees regardless of the
    /// process working directory.
    pub fn new(
        deploy_root: PathBuf,
        update_dir: PathBuf,
        config: PathBuf,
        home: OsString,
        pwd: OsString,
    ) -> Result<Self, String> {
        Ok(Self {
            deploy_root: absolute_path("deployment root", deploy_root)?,
            update_dir: absolute_path("update directory", update_dir)?,
            config: absolute_path("config file", config)?,
            home,
            pwd,
        })
    }

    /// Use the fixed container defaults unless overridden, and read `HOME` and `PWD` from the process environment.
    pub fn from_process(
        deploy: Option<PathBuf>,
        update: Option<PathBuf>,
        config: Option<PathBuf>,
    ) -> Result<Self, String> {
        let deploy_root = deploy.unwrap_or_else(|| PathBuf::from(DEFAULT_DEPLOY_ROOT));
        let update_dir = update.unwrap_or_else(|| PathBuf::from(DEFAULT_UPDATE_DIR));
        let config = config.unwrap_or_else(|| PathBuf::from(DEFAULT_CONFIG));
        let home = std::env::var_os("HOME")
            .ok_or_else(|| "the updater needs HOME in its environment".to_string())?;
        let pwd = std::env::var_os("PWD")
            .ok_or_else(|| "the updater needs PWD in its environment".to_string())?;
        Self::new(deploy_root, update_dir, config, home, pwd)
    }
}

fn absolute_path(label: &str, path: PathBuf) -> Result<PathBuf, String> {
    std::path::absolute(&path)
        .map_err(|error| format!("cannot resolve the {label} {}: {error}", path.display()))
}

/// Run one update and return the status recorded in `report.json`. `Err` is an infrastructure failure that prevented
/// the run or its state from being written.
pub fn apply(settings: &Settings) -> Result<Status, String> {
    fs::create_dir_all(&settings.update_dir).map_err(|error| {
        format!(
            "cannot create the update directory {}: {error}",
            settings.update_dir.display()
        )
    })?;
    let log_path = log::truncate(&settings.update_dir)?;
    let started_at = report::now_unix();
    let scratch = ScratchGuard::prepare(&settings.update_dir)?;

    let commit = match git::resolve_master(settings, &log_path) {
        Ok(commit) => commit,
        Err(reason) => {
            let conclusion = Conclusion::Failed {
                commit: None,
                previous: None,
                reason,
            };
            return conclude(settings, started_at, conclusion);
        }
    };
    let previous_commit = match report::read_deployment(&settings.update_dir) {
        Ok(deployment) => deployment.map(|deployment| deployment.commit),
        Err(reason) => {
            let conclusion = Conclusion::Failed {
                commit: Some(commit),
                previous: None,
                reason,
            };
            return conclude(settings, started_at, conclusion);
        }
    };
    if previous_commit.as_deref() == Some(commit.as_str()) {
        let _ = log::append_line(
            &log_path,
            &format!("already at {}\n", report::short(&commit)),
        );
        return conclude(settings, started_at, Conclusion::AlreadyCurrent { commit });
    }

    let overlay = match crate::config::read(&settings.config) {
        Ok(overlay) => overlay,
        Err(reason) => {
            let conclusion = Conclusion::Failed {
                commit: Some(commit),
                previous: previous_commit,
                reason,
            };
            return conclude(settings, started_at, conclusion);
        }
    };

    let running = Report::running(commit.clone(), previous_commit.clone(), started_at);
    report::write_report(&settings.update_dir, &running)?;

    let tree = match git::export_tree(settings, &log_path, scratch.path(), NEW_TREE, &commit) {
        Ok(tree) => tree,
        Err(reason) => {
            let conclusion = Conclusion::Failed {
                commit: Some(commit),
                previous: previous_commit,
                reason,
            };
            return conclude(settings, started_at, conclusion);
        }
    };

    if let Err(reason) = docker::build_updater(settings, &log_path, &tree) {
        append_compose_logs(settings, &log_path, &tree);
        let conclusion = Conclusion::Failed {
            commit: Some(commit),
            previous: previous_commit,
            reason,
        };
        return conclude(settings, started_at, conclusion);
    }

    let old_id = match docker::controller_id(settings, &log_path, &tree) {
        Ok(Some(id)) => Some(id),
        Ok(None) => {
            let _ = log::append_line(&log_path, "the old controller container id was empty\n");
            None
        }
        Err(reason) => {
            let _ = log::append_line(
                &log_path,
                &format!("could not read the old controller container id: {reason}\n"),
            );
            None
        }
    };

    let failure = Failure {
        settings,
        log_path: &log_path,
        scratch: scratch.path(),
        started_at,
        commit: &commit,
        previous: previous_commit.as_deref(),
        overlay,
    };
    if let Err(reason) = docker::compose_up(settings, &log_path, &tree, overlay) {
        return failure.finish(reason, &tree);
    }
    if let Err(reason) = verify_fresh_stack(settings, &log_path, &tree, old_id.as_deref()) {
        return failure.finish(reason, &tree);
    }
    let deployment = Deployment {
        commit: commit.clone(),
    };
    if let Err(reason) = report::write_deployment(&settings.update_dir, &deployment) {
        return failure.finish(reason, &tree);
    }
    conclude(
        settings,
        started_at,
        Conclusion::Succeeded {
            commit,
            previous: previous_commit,
        },
    )
}

fn conclude(
    settings: &Settings,
    started_at: u64,
    conclusion: Conclusion,
) -> Result<Status, String> {
    let report = conclusion.report(started_at, report::now_unix());
    let status = report.status;
    report::write_report(&settings.update_dir, &report)?;
    Ok(status)
}

fn verify_fresh_stack(
    settings: &Settings,
    log_path: &Path,
    tree: &Path,
    old_id: Option<&str>,
) -> Result<(), String> {
    let id = match docker::controller_id(settings, log_path, tree) {
        Ok(Some(id)) => id,
        Ok(None) => {
            return Err("the controller container id was empty after compose up".to_string());
        }
        Err(reason) => {
            return Err(format!(
                "could not read the new controller container id: {reason}"
            ));
        }
    };
    if old_id == Some(id.as_str()) {
        return Err(format!(
            "the controller container was not replaced (id {id} is unchanged)"
        ));
    }
    docker::health(settings, log_path, tree, "controller")?;
    docker::health(settings, log_path, tree, "broker")?;
    Ok(())
}

struct Failure<'a> {
    settings: &'a Settings,
    log_path: &'a Path,
    scratch: &'a Path,
    started_at: u64,
    commit: &'a str,
    previous: Option<&'a str>,
    overlay: ComposeOverlay,
}

impl Failure<'_> {
    fn finish(self, reason: String, failing_tree: &Path) -> Result<Status, String> {
        append_compose_logs(self.settings, self.log_path, failing_tree);
        let Some(previous) = self.previous else {
            let conclusion = Conclusion::NoPreviousState {
                commit: self.commit.to_string(),
                reason,
            };
            return conclude(self.settings, self.started_at, conclusion);
        };
        if let Err(rollback_reason) = git::verify_previous(self.settings, self.log_path, previous) {
            let conclusion = Conclusion::RollbackFailed {
                commit: self.commit.to_string(),
                previous: previous.to_string(),
                reason,
                rollback_reason,
            };
            return conclude(self.settings, self.started_at, conclusion);
        }
        let rollback_tree = match git::export_tree(
            self.settings,
            self.log_path,
            self.scratch,
            ROLLBACK_TREE,
            previous,
        ) {
            Ok(tree) => tree,
            Err(rollback_reason) => {
                let conclusion = Conclusion::RollbackFailed {
                    commit: self.commit.to_string(),
                    previous: previous.to_string(),
                    reason,
                    rollback_reason,
                };
                return conclude(self.settings, self.started_at, conclusion);
            }
        };
        if let Err(rollback_reason) =
            rollback(self.settings, self.log_path, &rollback_tree, self.overlay)
        {
            append_compose_logs(self.settings, self.log_path, &rollback_tree);
            let conclusion = Conclusion::RollbackFailed {
                commit: self.commit.to_string(),
                previous: previous.to_string(),
                reason,
                rollback_reason,
            };
            return conclude(self.settings, self.started_at, conclusion);
        }
        let conclusion = Conclusion::RolledBack {
            commit: self.commit.to_string(),
            previous: previous.to_string(),
            reason,
        };
        conclude(self.settings, self.started_at, conclusion)
    }
}

fn rollback(
    settings: &Settings,
    log_path: &Path,
    tree: &Path,
    overlay: ComposeOverlay,
) -> Result<(), String> {
    docker::build_updater(settings, log_path, tree)?;
    docker::compose_up(settings, log_path, tree, overlay)?;
    docker::health(settings, log_path, tree, "controller")?;
    docker::health(settings, log_path, tree, "broker")?;
    Ok(())
}

fn append_compose_logs(settings: &Settings, log_path: &Path, tree: &Path) {
    if let Err(reason) = docker::compose_logs(settings, log_path, tree) {
        let _ = log::append_line(
            log_path,
            &format!("could not append the controller and broker logs: {reason}\n"),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sentinel(value: &str) -> OsString {
        OsString::from(value)
    }

    #[test]
    fn settings_absolutizes_relative_paths_and_keeps_absolute_ones() {
        let cwd = std::env::current_dir().expect("current dir");
        let relative = Settings::new(
            PathBuf::from("relative/deploy"),
            PathBuf::from("relative/update"),
            PathBuf::from("relative/config.toml"),
            sentinel("/sentinel/home"),
            sentinel("/sentinel/pwd"),
        )
        .expect("relative settings");
        assert_eq!(relative.deploy_root, cwd.join("relative/deploy"));
        assert_eq!(relative.update_dir, cwd.join("relative/update"));
        assert_eq!(relative.config, cwd.join("relative/config.toml"));
        assert!(relative.deploy_root.is_absolute());
        assert!(relative.update_dir.is_absolute());
        assert!(relative.config.is_absolute());

        let absolute = Settings::new(
            PathBuf::from(DEFAULT_DEPLOY_ROOT),
            PathBuf::from(DEFAULT_UPDATE_DIR),
            PathBuf::from(DEFAULT_CONFIG),
            sentinel("/sentinel/home"),
            sentinel("/sentinel/pwd"),
        )
        .expect("absolute settings");
        assert_eq!(absolute.deploy_root, PathBuf::from(DEFAULT_DEPLOY_ROOT));
        assert_eq!(absolute.update_dir, PathBuf::from(DEFAULT_UPDATE_DIR));
        assert_eq!(absolute.config, PathBuf::from(DEFAULT_CONFIG));
    }

    #[test]
    fn settings_refuses_an_empty_path() {
        let error = Settings::new(
            PathBuf::new(),
            PathBuf::from(DEFAULT_UPDATE_DIR),
            PathBuf::from(DEFAULT_CONFIG),
            sentinel("/sentinel/home"),
            sentinel("/sentinel/pwd"),
        )
        .expect_err("empty deployment root");
        assert!(error.contains("deployment root"), "{error}");

        let error = Settings::new(
            PathBuf::from(DEFAULT_DEPLOY_ROOT),
            PathBuf::new(),
            PathBuf::from(DEFAULT_CONFIG),
            sentinel("/sentinel/home"),
            sentinel("/sentinel/pwd"),
        )
        .expect_err("empty update directory");
        assert!(error.contains("update directory"), "{error}");

        let error = Settings::new(
            PathBuf::from(DEFAULT_DEPLOY_ROOT),
            PathBuf::from(DEFAULT_UPDATE_DIR),
            PathBuf::new(),
            sentinel("/sentinel/home"),
            sentinel("/sentinel/pwd"),
        )
        .expect_err("empty config file");
        assert!(error.contains("config file"), "{error}");
    }
}
