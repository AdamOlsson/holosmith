//! The Retrospective container's run arguments.
//!
//! One-shot `pi -p` in the base image with no Docker socket, no egress or MCP proxy and only `/out` writable.
//! The run takes no request values: paths, model, thinking, prompt and command are fixed in shared core values
//! and the machine's settings.

use std::path::PathBuf;

use holosmith_core::container::{
    Limits, ResourceSource, SessionShape, bind_mount_argument, configured_resources, resource_at,
};
use holosmith_core::retrospect as shared;

use crate::policy::Refusal;
use crate::policy::retrospect::ResolvedPaths;
use crate::settings::Settings;

/// The delegation extension's fixed path inside the base image.
pub const SUBAGENTS: &str = crate::containers::session::SUBAGENTS;

/// One composed Retrospective container: image, mounts and the shared session shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetrospectContainer {
    pub image: String,
    pub repo: PathBuf,
    pub archive: PathBuf,
    pub reports: PathBuf,
    pub out: PathBuf,
    pub shape: SessionShape,
    pub resources: Vec<ResourceSource>,
}

impl RetrospectContainer {
    /// Build from validated machine settings: every path comes from [`crate::policy::retrospect::validate`].
    pub fn build(settings: &Settings) -> Result<Self, Refusal> {
        let ResolvedPaths {
            repo,
            archive,
            out,
            reports,
        } = crate::policy::retrospect::validate(settings)?;
        let limits = Limits {
            cpus: settings.config.container_cpus,
            memory_mb: settings.config.container_memory_mb,
            pids: settings.config.container_pids,
        };
        let resources = configured_resources(
            &settings.config.agent.skill_dirs,
            &settings.config.agent.prompt_dirs,
        );
        crate::policy::mounts::validate_resources(
            settings,
            std::path::Path::new(shared::PI_HOME_AT),
            &resources,
        )?;
        Ok(Self {
            image: settings.config.base_image.clone(),
            repo,
            archive,
            reports,
            out,
            shape: SessionShape::of(&settings.config.data_root, limits),
            resources,
        })
    }

    /// The command after the image: one-shot pi with the delegation extension, the host resource sources and the
    /// staged prompt file.
    pub fn command(&self) -> Vec<String> {
        let mut command = [
            "pi",
            "-p",
            "--approve",
            "-e",
            SUBAGENTS,
            "--model",
            shared::MODEL,
            "--thinking",
            shared::THINKING,
        ]
        .map(str::to_string)
        .to_vec();
        for source in &self.resources {
            command.push(source.kind.flag().to_string());
            command.push(
                resource_at(
                    std::path::Path::new(shared::PI_HOME_AT),
                    source.kind,
                    source.index,
                )
                .display()
                .to_string(),
            );
        }
        command.push(format!("@{}/{}", shared::OUT_AT, shared::PROMPT_FILE));
        command
    }

    /// The exact `docker run` argument vector, with no request-supplied value in it.
    pub fn run_args(&self) -> Vec<String> {
        let mut arguments = vec![
            "run".to_string(),
            "--rm".to_string(),
            "--init".to_string(),
            "--name".to_string(),
            shared::CONTAINER_NAME.to_string(),
            "--network".to_string(),
            shared::NETWORK_NAME.to_string(),
        ];
        arguments.extend(self.shape.hardening_at(shared::WORKDIR));
        arguments.extend(self.shape.limit_flags());
        arguments.extend(self.shape.identity());
        for (name, value) in [
            ("PI_CODING_AGENT_DIR", shared::PI_HOME_AT),
            ("PI_OFFLINE", "1"),
            ("PI_SKIP_VERSION_CHECK", "1"),
            ("PI_TELEMETRY", "0"),
        ] {
            arguments.push("--env".to_string());
            arguments.push(format!("{name}={value}"));
        }
        for (host, at, read_only) in [
            (&self.repo, shared::REPO_AT, true),
            (&self.archive, shared::ARCHIVE_AT, true),
            (&self.reports, shared::REPORTS_AT, true),
            (&self.out, shared::OUT_AT, false),
        ] {
            arguments.push("-v".to_string());
            arguments.push(if read_only {
                format!("{}:{at}:ro", host.display())
            } else {
                format!("{}:{at}", host.display())
            });
        }
        for source in &self.resources {
            let at = resource_at(
                std::path::Path::new(shared::PI_HOME_AT),
                source.kind,
                source.index,
            );
            arguments.push("--mount".to_string());
            arguments.push(bind_mount_argument(&source.host, &at, true));
        }
        arguments.push(self.image.clone());
        arguments.extend(self.command());
        arguments
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    use holosmith_core::config::Config;
    use holosmith_proxy::key::{self, Secrets};

    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "holosmith-broker-retrospect-{label}-{}-{}",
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
        std::fs::create_dir_all(projects.join("holosmith")).expect("checkout");
        std::fs::create_dir_all(data.join("archive/holosmith")).expect("archive");
        std::fs::create_dir_all(data.join("retrospect/run/out")).expect("output staging");
        std::fs::create_dir_all(data.join("retrospect/run/reports")).expect("reports staging");
        std::fs::create_dir_all(data.join("secrets")).expect("secrets");
        let helper = root.join("holosmith");
        std::fs::write(&helper, b"#!/bin/sh\n").expect("helper");
        let config = Config {
            data_root: data,
            projects_root: projects,
            base_image: "holosmith-base:test".to_string(),
            ..Config::default()
        };
        (scratch, Settings::new(config, helper))
    }

    fn flag_value(arguments: &[String], flag: &str) -> Option<String> {
        arguments
            .windows(2)
            .find(|pair| pair[0] == flag)
            .map(|pair| pair[1].clone())
    }

    fn all_flag_values(arguments: &[String], flag: &str) -> Vec<String> {
        arguments
            .windows(2)
            .filter(|pair| pair[0] == flag)
            .map(|pair| pair[1].clone())
            .collect()
    }

    #[test]
    fn the_run_arguments_are_the_fixed_one_shot_shape() {
        let (scratch, settings) = machine("args");
        let container = RetrospectContainer::build(&settings).expect("valid container");
        assert_eq!(container.image, "holosmith-base:test");
        assert_eq!(
            container.command(),
            vec![
                "pi",
                "-p",
                "--approve",
                "-e",
                "/usr/local/lib/node_modules/pi-subagents",
                "--model",
                "opencode-go/deepseek-v4.1-flash",
                "--thinking",
                "high",
                "@/out/PROMPT.md",
            ]
        );
        let arguments = container.run_args();
        assert_eq!(
            &arguments[..7],
            [
                "run",
                "--rm",
                "--init",
                "--name",
                "retrospect",
                "--network",
                "retrospect-network",
            ]
        );
        assert_eq!(
            flag_value(&arguments, "--name").as_deref(),
            Some("retrospect")
        );
        assert_eq!(
            flag_value(&arguments, "--network").as_deref(),
            Some("retrospect-network")
        );
        assert_eq!(flag_value(&arguments, "--cap-drop").as_deref(), Some("ALL"));
        assert_eq!(
            flag_value(&arguments, "--security-opt").as_deref(),
            Some("no-new-privileges")
        );
        assert_eq!(flag_value(&arguments, "--workdir").as_deref(), Some("/out"));
        assert_eq!(flag_value(&arguments, "--cpus").as_deref(), Some("2"));
        assert_eq!(flag_value(&arguments, "--memory").as_deref(), Some("4096m"));
        assert_eq!(
            flag_value(&arguments, "--pids-limit").as_deref(),
            Some("512")
        );
        assert_eq!(
            flag_value(&arguments, "--user"),
            holosmith_core::container::owner_of(&settings.config.data_root)
                .map(|(uid, gid)| format!("{uid}:{gid}"))
        );
        assert_eq!(
            all_flag_values(&arguments, "--env"),
            [
                "PI_CODING_AGENT_DIR=/out/pi-home",
                "PI_OFFLINE=1",
                "PI_SKIP_VERSION_CHECK=1",
                "PI_TELEMETRY=0",
            ]
        );
        let root = &scratch.0;
        assert_eq!(
            all_flag_values(&arguments, "-v"),
            [
                format!(
                    "{}:/holosmith:ro",
                    root.join("projects/holosmith").display()
                ),
                format!(
                    "{}:/archive/holosmith:ro",
                    root.join("data/archive/holosmith").display()
                ),
                format!(
                    "{}:/retrospect:ro",
                    root.join("data/retrospect/run/reports").display()
                ),
                format!("{}:/out", root.join("data/retrospect/run/out").display()),
            ]
        );
        let image_at = arguments
            .iter()
            .position(|word| word == "holosmith-base:test")
            .expect("the base image");
        assert_eq!(
            &arguments[image_at + 1..],
            container.command().as_slice(),
            "the command follows the image"
        );
    }

    #[test]
    fn configured_host_resources_are_mounted_read_only_and_passed_to_pi() {
        let (_scratch, mut settings) = machine("host-resources");
        settings.config.agent.skill_dirs = vec![PathBuf::from("/host/skills")];
        settings.config.agent.prompt_dirs = vec![PathBuf::from("/host/prompts")];
        let container = RetrospectContainer::build(&settings).expect("valid container");
        assert_eq!(
            container.command(),
            vec![
                "pi",
                "-p",
                "--approve",
                "-e",
                "/usr/local/lib/node_modules/pi-subagents",
                "--model",
                "opencode-go/deepseek-v4.1-flash",
                "--thinking",
                "high",
                "--skill",
                "/out/pi-home/resources/skills/0",
                "--prompt-template",
                "/out/pi-home/resources/prompts/0",
                "@/out/PROMPT.md",
            ]
        );
        let arguments = container.run_args();
        assert_eq!(
            all_flag_values(&arguments, "--mount"),
            [
                "type=bind,source=/host/skills,target=/out/pi-home/resources/skills/0,readonly",
                "type=bind,source=/host/prompts,target=/out/pi-home/resources/prompts/0,readonly",
            ]
        );
    }

    #[test]
    fn the_run_carries_no_privilege_proxy_or_secret_mount_or_flag() {
        let (_scratch, settings) = machine("forbidden");
        let container = RetrospectContainer::build(&settings).expect("valid container");
        let arguments = container.run_args();
        for forbidden in [
            "--privileged",
            "--cap-add",
            "--device",
            "--group-add",
            "--runtime",
            "--entrypoint",
            "-i",
            "-it",
            "--detach",
            "--network-alias",
        ] {
            assert!(
                !arguments.iter().any(|word| word == forbidden),
                "{forbidden} reached the retro run args: {arguments:?}"
            );
        }
        assert!(
            !arguments.iter().any(|word| word.contains("docker.sock")),
            "the host Docker socket was mounted: {arguments:?}"
        );
        assert!(
            !arguments.iter().any(|word| word.contains("secrets")),
            "the secrets directory was mounted: {arguments:?}"
        );
        let environment = all_flag_values(&arguments, "--env");
        for forbidden in [
            "HTTPS_PROXY",
            "HTTP_PROXY",
            "NO_PROXY",
            "HOLOSMITH_SESSION_PINNED_PROXY",
            "GIT_CONFIG_GLOBAL",
        ] {
            assert!(
                !environment
                    .iter()
                    .any(|entry| entry.starts_with(&format!("{forbidden}="))),
                "{forbidden} reached the environment: {environment:?}"
            );
        }
        // A real provider key in a fixture secret set never reaches any argument or environment string.
        let secrets = Secrets {
            providers: BTreeMap::from([(
                shared::PROVIDER.to_string(),
                "real-very-secret-provider-key".to_string(),
            )]),
            tools: BTreeMap::new(),
            sessions: BTreeMap::new(),
        };
        let rendered = arguments.join("\n");
        assert!(!key::contains_real_key(&secrets, &rendered));
        let dummy = "hs-dummy-fixture";
        let models = key::models(&secrets, dummy);
        assert!(models.contains(dummy));
        assert!(!key::contains_real_key(&secrets, &models));
    }

    #[test]
    fn a_missing_checkout_archive_or_staging_refuses_before_composition() {
        let (scratch, settings) = machine("missing-checkout");
        std::fs::remove_dir(scratch.0.join("projects/holosmith")).expect("remove checkout");
        let error = RetrospectContainer::build(&settings).expect_err("missing checkout");
        assert_eq!(error.code, "retrospect_checkout_missing");
        assert!(
            error.sentence.contains("projects/holosmith"),
            "{}",
            error.sentence
        );
    }

    #[test]
    fn a_symlinked_checkout_outside_the_projects_root_is_refused() {
        let (scratch, settings) = machine("symlink");
        let outside = scratch.0.join("outside");
        std::fs::create_dir_all(&outside).expect("outside dir");
        let repo = scratch.0.join("projects/holosmith");
        std::fs::remove_dir(&repo).expect("remove repo");
        std::os::unix::fs::symlink(&outside, &repo).expect("symlink");
        let error = RetrospectContainer::build(&settings).expect_err("symlink escape");
        assert_eq!(error.code, "mount_not_allowed");
    }

    #[test]
    fn missing_staging_is_mount_missing() {
        let (scratch, settings) = machine("missing-staging");
        std::fs::remove_dir(scratch.0.join("data/retrospect/run/out")).expect("remove out");
        let error = RetrospectContainer::build(&settings).expect_err("missing staging");
        assert_eq!(error.code, "mount_missing");
        assert!(
            error.sentence.contains("retrospect/run/out"),
            "{}",
            error.sentence
        );
    }

    #[test]
    fn the_workdir_constant_matches_the_mount() {
        assert_eq!(shared::WORKDIR, Path::new(shared::OUT_AT));
    }
}
