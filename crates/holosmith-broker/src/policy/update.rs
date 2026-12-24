//! Policy for the ephemeral updater: fixed host paths and operator environment validation.
//!
//! The broker composes the updater's mount and flag vector itself; a request carries nothing, and the operator
//! environment is validated once at startup so a missing checkout refuses before the broker binds its socket.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::policy::Refusal;
use crate::policy::mounts_whitelist::clean_absolute;
use crate::settings::UpdateEnvironment;

/// Where Compose mounts the host deployment checkout for startup validation.
pub const DEPLOYMENT_MOUNT: &str = "/deployment";
/// Where the updater container mounts the deployment checkout read-only.
pub const DEPLOY_AT: &str = "/deploy";
/// Where the updater container mounts `<data_root>/update` read-write.
pub const UPDATE_AT: &str = "/var/lib/holosmith/data/update";
/// The fixed deployment layout config the updater reads for `[dictation] gpu`, mounted read-only.
pub const CONFIG_AT: &str = "/var/lib/holosmith/config.toml";
/// The host Docker socket the updater is the one broker-composed container allowed to mount.
pub const DOCKER_SOCKET: &str = "/var/run/docker.sock";
/// The update directory under a machine's data root.
pub const UPDATE_DIR: &str = "update";
/// The fixed local image tag the broker launches.
pub const UPDATER_IMAGE: &str = "holosmith-updater:local";
/// The argument that lets the updater binary run; an accidental Compose start cannot begin an update without it.
pub const APPLY_ARG: &str = "--apply";

/// The refusal for a broker started without a validated deployment environment.
pub fn unconfigured_refusal() -> Refusal {
    Refusal::new(
        "update_unconfigured",
        "the broker was not given the updater's deployment environment (HOLOSMITH_DEPLOYMENT_ROOT and HOME), \
         so it cannot launch an update: set both in compose.yaml's broker service environment and restart the \
         broker",
    )
}

/// Startup validation of a deployment checkout directory: `compose.yaml` must be a file and `.git` must exist.
///
/// The refusal names the path and the fix rather than a Docker error.
pub fn validate_deployment_checkout(path: &Path) -> Result<(), Refusal> {
    let checkout = path.display();
    if !path.join("compose.yaml").is_file() {
        return Err(Refusal::new(
            "update_unconfigured",
            format!(
                "the deployment checkout {checkout} has no compose.yaml, so the broker cannot validate it for \
                 an update: mount the deployment checkout at {DEPLOYMENT_MOUNT}:ro (source: ${{PWD}} in \
                 compose.yaml), set HOLOSMITH_DEPLOYMENT_ROOT and HOME for the broker service, and restart the \
                 broker"
            ),
        ));
    }
    if !path.join(".git").exists() {
        return Err(Refusal::new(
            "update_unconfigured",
            format!(
                "the deployment checkout {checkout} has no .git, so an update has no repository to build: mount \
                 the deployment checkout at {DEPLOYMENT_MOUNT}:ro (source: ${{PWD}} in compose.yaml), set \
                 HOLOSMITH_DEPLOYMENT_ROOT and HOME for the broker service, and restart the broker"
            ),
        ));
    }
    Ok(())
}

/// Parse and validate the broker's two required environment values, then validate the deployment checkout.
///
/// `deployment_checkout` is [`DEPLOYMENT_MOUNT`] in Compose. For a host or test run where that directory does not
/// exist, the caller may pass the `HOLOSMITH_DEPLOYMENT_ROOT` path instead; the production Compose path always
/// validates `/deployment`.
pub fn update_environment(
    deployment_root: Option<&OsStr>,
    home: Option<&OsStr>,
    deployment_checkout: &Path,
) -> Result<UpdateEnvironment, String> {
    let deployment_root = required_path(
        deployment_root,
        "HOLOSMITH_DEPLOYMENT_ROOT",
        "the broker has no deployment checkout to mount into the updater",
    )?;
    if !clean_absolute(&deployment_root) {
        return Err(format!(
            "HOLOSMITH_DEPLOYMENT_ROOT is {}, which is not an absolute path without `..`, so the broker has no \
             deployment checkout to mount into the updater: set HOLOSMITH_DEPLOYMENT_ROOT to the deployment \
             checkout path (Compose passes ${{PWD}}) and HOME in the broker service environment, then restart \
             the broker",
            deployment_root.display()
        ));
    }
    let home = required_path(home, "HOME", "the updater has no home directory")?;
    if !home.is_absolute() {
        return Err(format!(
            "HOME is {}, which is not an absolute path, so the updater has no home directory: set HOME (Compose \
             passes ${{HOME}}) and HOLOSMITH_DEPLOYMENT_ROOT in the broker service environment, then restart the \
             broker",
            home.display()
        ));
    }
    validate_deployment_checkout(deployment_checkout).map_err(|refusal| refusal.sentence)?;
    Ok(UpdateEnvironment {
        deployment_root,
        home,
    })
}

fn required_path(value: Option<&OsStr>, name: &str, why: &str) -> Result<PathBuf, String> {
    match value {
        Some(raw) if !raw.is_empty() => Ok(PathBuf::from(raw)),
        _ => Err(format!(
            "{name} is not set, so {why}: set HOLOSMITH_DEPLOYMENT_ROOT to the deployment checkout path (Compose \
             passes ${{PWD}}) and HOME (Compose passes ${{HOME}}) in the broker service environment, then \
             restart the broker"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "holosmith-broker-update-policy-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("scratch dir");
        path
    }

    fn checkout(root: &Path) -> PathBuf {
        let path = root.join("checkout");
        std::fs::create_dir_all(&path).expect("checkout dir");
        std::fs::write(path.join("compose.yaml"), "name: test\n").expect("compose file");
        std::fs::create_dir_all(path.join(".git")).expect(".git directory");
        path
    }

    #[test]
    fn a_valid_environment_names_the_checkout_and_home() {
        let root = scratch("valid");
        let checkout = checkout(&root);
        let env = update_environment(
            Some(root.as_os_str()),
            Some(Path::new("/home/operator").as_os_str()),
            &checkout,
        )
        .expect("valid environment");
        assert_eq!(env.deployment_root, root);
        assert_eq!(env.home, PathBuf::from("/home/operator"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_or_relative_environment_values_refuse_with_the_fix() {
        let root = scratch("env");
        let checkout = checkout(&root);
        for (deployment, home, needle) in [
            (
                None,
                Some(OsStr::new("/home/operator")),
                "HOLOSMITH_DEPLOYMENT_ROOT",
            ),
            (
                Some(OsStr::new("")),
                Some(OsStr::new("/home/operator")),
                "HOLOSMITH_DEPLOYMENT_ROOT",
            ),
            (
                Some(OsStr::new("relative")),
                Some(OsStr::new("/home/operator")),
                "HOLOSMITH_DEPLOYMENT_ROOT",
            ),
            (Some(root.as_os_str()), None, "HOME"),
            (Some(root.as_os_str()), Some(OsStr::new("relative")), "HOME"),
        ] {
            let sentence = update_environment(deployment, home, &checkout)
                .expect_err("an invalid environment is refused");
            assert!(sentence.contains(needle), "{sentence}");
            assert!(sentence.contains("restart the broker"), "{sentence}");
        }
        let parent = root.join("a/../b");
        let sentence = update_environment(
            Some(parent.as_os_str()),
            Some(OsStr::new("/home/operator")),
            &checkout,
        )
        .expect_err("a parent component is refused");
        assert!(sentence.contains(".."), "{sentence}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_checkout_without_compose_or_git_refuses_naming_the_path_and_fix() {
        let root = scratch("checkout");
        let path = root.join("checkout");
        std::fs::create_dir_all(&path).expect("dir");
        let error = validate_deployment_checkout(&path).expect_err("no compose.yaml");
        assert_eq!(error.code, "update_unconfigured");
        assert!(
            error.sentence.contains(&path.display().to_string()),
            "{}",
            error.sentence
        );
        assert!(
            error.sentence.contains("compose.yaml"),
            "{}",
            error.sentence
        );
        assert!(error.sentence.contains("mount"), "{}", error.sentence);

        std::fs::write(path.join("compose.yaml"), "name: test\n").expect("compose");
        let error = validate_deployment_checkout(&path).expect_err("no .git");
        assert_eq!(error.code, "update_unconfigured");
        assert!(error.sentence.contains(".git"), "{}", error.sentence);
        assert!(
            error.sentence.contains("restart the broker"),
            "{}",
            error.sentence
        );

        // A linked-worktree `.git` file satisfies the checkout check.
        std::fs::write(path.join(".git"), "gitdir: /elsewhere\n").expect(".git file");
        validate_deployment_checkout(&path).expect("a linked-worktree checkout validates");
        let _ = std::fs::remove_dir_all(&root);
    }
}
