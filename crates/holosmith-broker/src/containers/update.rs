//! The ephemeral updater container's fixed run arguments.
//!
//! The updater is the one container the broker composes that mounts the host Docker socket, and it is fixed here:
//! no request value reaches its flags, mounts or environment. It runs detached under the fixed container name with
//! the deployment checkout read-only at `/deploy` and `<data_root>/update` writable at `/var/lib/holosmith/data/update`.

use std::path::PathBuf;

use holosmith_core::broker_protocol::UPDATER_CONTAINER_NAME;
use holosmith_core::container::owner_of;

use crate::policy::Refusal;
use crate::policy::mounts_whitelist::clean_absolute;
use crate::policy::update::{
    APPLY_ARG, CONFIG_AT, DEPLOY_AT, DOCKER_SOCKET, UPDATE_AT, UPDATE_DIR, UPDATER_IMAGE,
    unconfigured_refusal,
};
use crate::settings::Settings;

/// One composed updater container: the fixed name, local image, identity and four host paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdaterContainer {
    pub name: String,
    pub image: String,
    pub user: (u32, u32),
    pub deployment_root: PathBuf,
    pub data_root: PathBuf,
    pub home: PathBuf,
}

impl UpdaterContainer {
    /// Build from machine settings once the update directory exists; every path comes from the settings.
    pub fn build(settings: &Settings) -> Result<Self, Refusal> {
        let Some(update) = &settings.update else {
            return Err(unconfigured_refusal());
        };
        if !clean_absolute(&update.deployment_root) {
            return Err(unconfigured_refusal());
        }
        let Some(user) = owner_of(&settings.config.data_root) else {
            return Err(Refusal::new(
                "update_dir_failed",
                format!(
                    "the updater's data root {} could not be read, so its owner cannot be named: check the data \
                     root and restart the broker",
                    settings.config.data_root.display()
                ),
            ));
        };
        Ok(Self {
            name: UPDATER_CONTAINER_NAME.to_string(),
            image: UPDATER_IMAGE.to_string(),
            user,
            deployment_root: update.deployment_root.clone(),
            data_root: settings.config.data_root.clone(),
            home: update.home.clone(),
        })
    }

    /// The exact `docker run` argument vector, with no request-supplied value in it.
    pub fn run_args(&self) -> Vec<String> {
        let update_dir = self.data_root.join(UPDATE_DIR);
        vec![
            "run".to_string(),
            "--rm".to_string(),
            "--detach".to_string(),
            "--name".to_string(),
            self.name.clone(),
            "--network".to_string(),
            "host".to_string(),
            "--cap-drop".to_string(),
            "ALL".to_string(),
            "--security-opt".to_string(),
            "no-new-privileges".to_string(),
            "--user".to_string(),
            format!("{}:{}", self.user.0, self.user.1),
            "-v".to_string(),
            format!("{DOCKER_SOCKET}:{DOCKER_SOCKET}"),
            "-v".to_string(),
            format!("{}:{DEPLOY_AT}:ro", self.deployment_root.display()),
            "-v".to_string(),
            format!("{}:{UPDATE_AT}", update_dir.display()),
            "-v".to_string(),
            format!("{CONFIG_AT}:{CONFIG_AT}:ro"),
            "--env".to_string(),
            format!("HOME={}", self.home.display()),
            "--env".to_string(),
            format!("PWD={}", self.deployment_root.display()),
            self.image.clone(),
            APPLY_ARG.to_string(),
            "--config".to_string(),
            CONFIG_AT.to_string(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use holosmith_core::config::Config;

    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "holosmith-broker-update-container-{label}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or_default()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("scratch dir");
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn machine(label: &str) -> (Scratch, Settings) {
        let scratch = Scratch::new(label);
        let root = scratch.0.clone();
        let data = root.join("data");
        let projects = root.join("projects");
        let deployment = root.join("deployment");
        let home = root.join("home");
        std::fs::create_dir_all(&data).expect("data root");
        std::fs::create_dir_all(&projects).expect("projects root");
        std::fs::create_dir_all(&deployment).expect("deployment");
        std::fs::create_dir_all(&home).expect("home");
        let helper = root.join("holosmith");
        std::fs::write(&helper, b"#!/bin/sh\n").expect("helper");
        let config = Config {
            data_root: data,
            projects_root: projects,
            base_image: "holosmith-base:test".to_string(),
            ..Config::default()
        };
        let settings = Settings::new(config, helper).with_update_environment(deployment, home);
        (scratch, settings)
    }

    fn all_flag_values(arguments: &[String], flag: &str) -> Vec<String> {
        arguments
            .windows(2)
            .filter(|pair| pair[0] == flag)
            .map(|pair| pair[1].clone())
            .collect()
    }

    #[test]
    fn the_run_arguments_are_the_fixed_ephemeral_vector() {
        let (scratch, settings) = machine("args");
        let container = UpdaterContainer::build(&settings).expect("valid container");
        let (uid, gid) = owner_of(&settings.config.data_root).expect("data root owner");
        let root = &scratch.0;
        let deployment = root.join("deployment");
        assert_eq!(
            container.run_args(),
            vec![
                "run".to_string(),
                "--rm".to_string(),
                "--detach".to_string(),
                "--name".to_string(),
                "holosmith-updater".to_string(),
                "--network".to_string(),
                "host".to_string(),
                "--cap-drop".to_string(),
                "ALL".to_string(),
                "--security-opt".to_string(),
                "no-new-privileges".to_string(),
                "--user".to_string(),
                format!("{uid}:{gid}"),
                "-v".to_string(),
                "/var/run/docker.sock:/var/run/docker.sock".to_string(),
                "-v".to_string(),
                format!("{}:/deploy:ro", deployment.display()),
                "-v".to_string(),
                format!(
                    "{}:/var/lib/holosmith/data/update",
                    root.join("data/update").display()
                ),
                "-v".to_string(),
                "/var/lib/holosmith/config.toml:/var/lib/holosmith/config.toml:ro".to_string(),
                "--env".to_string(),
                format!("HOME={}", root.join("home").display()),
                "--env".to_string(),
                format!("PWD={}", deployment.display()),
                "holosmith-updater:local".to_string(),
                "--apply".to_string(),
                "--config".to_string(),
                "/var/lib/holosmith/config.toml".to_string(),
            ]
        );
    }

    #[test]
    fn the_run_mounts_four_paths_and_only_the_updater_carries_the_socket() {
        let (_scratch, settings) = machine("mounts");
        let container = UpdaterContainer::build(&settings).expect("valid container");
        let arguments = container.run_args();
        let mounts = all_flag_values(&arguments, "-v");
        assert_eq!(mounts.len(), 4, "{mounts:?}");
        let socket = mounts
            .iter()
            .filter(|mount| mount.contains("docker.sock"))
            .count();
        assert_eq!(socket, 1, "{mounts:?}");
        assert_eq!(mounts[1].split(':').nth(1), Some("/deploy"), "{mounts:?}");
        assert!(mounts[1].ends_with(":ro"), "{mounts:?}");
        assert_eq!(
            mounts[2].split(':').nth(1),
            Some("/var/lib/holosmith/data/update"),
            "{mounts:?}"
        );
        assert_eq!(
            mounts[3], "/var/lib/holosmith/config.toml:/var/lib/holosmith/config.toml:ro",
            "{mounts:?}"
        );
    }

    #[test]
    fn the_run_carries_no_extra_privilege_limit_entrypoint_or_environment() {
        let (_scratch, settings) = machine("forbidden");
        let container = UpdaterContainer::build(&settings).expect("valid container");
        let arguments = container.run_args();
        for forbidden in [
            "--privileged",
            "--cap-add",
            "--device",
            "--group-add",
            "--runtime",
            "--entrypoint",
            "--init",
            "--cpus",
            "--memory",
            "--pids-limit",
            "--network-alias",
            "-i",
            "-it",
        ] {
            assert!(
                !arguments.iter().any(|word| word == forbidden),
                "{forbidden} reached the updater run args: {arguments:?}"
            );
        }
        let environment = all_flag_values(&arguments, "--env");
        assert_eq!(environment.len(), 2, "{environment:?}");
        assert!(environment[0].starts_with("HOME="), "{environment:?}");
        assert!(environment[1].starts_with("PWD="), "{environment:?}");
        for forbidden in [
            "DOCKER_HOST",
            "HTTPS_PROXY",
            "HTTP_PROXY",
            "NO_PROXY",
            "GIT_CONFIG_GLOBAL",
        ] {
            assert!(
                !environment
                    .iter()
                    .any(|entry| entry.starts_with(&format!("{forbidden}="))),
                "{forbidden} reached the environment: {environment:?}"
            );
        }
        assert!(
            !arguments.iter().any(|word| word.contains("secrets")),
            "the secrets directory was mounted: {arguments:?}"
        );
    }

    #[test]
    fn a_missing_update_environment_refuses_update_unconfigured() {
        let (scratch, settings) = machine("unconfigured");
        let mut unconfigured = settings;
        unconfigured.update = None;
        let error = UpdaterContainer::build(&unconfigured).expect_err("no update environment");
        assert_eq!(error.code, "update_unconfigured");
        assert!(
            error.sentence.contains("HOLOSMITH_DEPLOYMENT_ROOT"),
            "{}",
            error.sentence
        );
        assert!(error.sentence.contains("HOME"), "{}", error.sentence);
        drop(scratch);
    }

    #[test]
    fn a_relative_deployment_root_is_refused_as_unconfigured() {
        let (_scratch, settings) = machine("relative");
        let mut relative = settings;
        relative
            .update
            .as_mut()
            .expect("update environment")
            .deployment_root = PathBuf::from("deployment");
        let error = UpdaterContainer::build(&relative).expect_err("relative deployment root");
        assert_eq!(error.code, "update_unconfigured");
        assert!(
            error.sentence.contains("HOLOSMITH_DEPLOYMENT_ROOT"),
            "{}",
            error.sentence
        );
    }

    #[test]
    fn a_missing_data_root_refuses_naming_the_path() {
        let (scratch, mut settings) = machine("missing-data");
        let missing = scratch.0.join("missing-data");
        settings.config.data_root = missing.clone();
        let error = UpdaterContainer::build(&settings).expect_err("missing data root owner");
        assert_eq!(error.code, "update_dir_failed");
        assert!(
            error.sentence.contains(&missing.display().to_string()),
            "{}",
            error.sentence
        );
    }
}
