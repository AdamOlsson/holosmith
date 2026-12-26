//! The one mount whitelist: which host paths a broker-owned container may bind.
//!
//! Session and companion containers see only the machine's two roots (plus the session helper file for sessions) and
//! never the secrets directory or Docker's socket.

use std::path::{Component, Path};

use holosmith_core::container::{ResourceKind, ResourceSource};

use crate::settings::Settings;

use super::Refusal;

/// Whether `path` is absolute and contains no lexical parent or current-directory components.
pub fn clean_absolute(path: &Path) -> bool {
    path.is_absolute()
        && !path
            .components()
            .any(|component| matches!(component, Component::ParentDir | Component::CurDir))
}

fn under(path: &Path, root: &Path) -> bool {
    if !clean_absolute(path) || !clean_absolute(root) {
        return false;
    }
    let lexical = path == root || path.starts_with(root);
    if !lexical {
        return false;
    }
    // A path that exists is compared by its real path, so a symlink under an allowed root cannot point outside it.
    let Ok(real_root) = std::fs::canonicalize(root) else {
        return true;
    };
    let Ok(real_path) = std::fs::canonicalize(path) else {
        return true;
    };
    real_path == real_root || real_path.starts_with(real_root)
}

fn same_real(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn is_secret_path(settings: &Settings, path: &Path) -> bool {
    let secrets = settings.config.data_root.join("secrets");
    under(path, &secrets) || path == secrets
}

/// Whether a session or companion mount source is inside the machine's allowed roots.
///
/// `helper` is the one shared binary path a session mounts; companions do not name it.
pub fn session_host_allowed(settings: &Settings, host: &Path, helper: Option<&Path>) -> bool {
    if !clean_absolute(host) || is_secret_path(settings, host) || host == settings.docker_socket {
        return false;
    }
    if let Some(helper) = helper
        && same_real(host, helper)
    {
        return true;
    }
    let data = &settings.config.data_root;
    let projects = &settings.config.projects_root;
    (under(host, data) || under(host, projects)) && !is_secret_path(settings, host)
}

/// Check one session/companion mount source's shape and whitelist membership.
pub fn validate_session_source(
    settings: &Settings,
    host: &Path,
    helper: Option<&Path>,
) -> Result<(), Refusal> {
    if !clean_absolute(host) {
        return Err(Refusal::new(
            "mount_not_allowed",
            format!(
                "{} is not an absolute mount path without `..`, so it may not be bound into a session",
                host.display()
            ),
        ));
    }
    if is_secret_path(settings, host) {
        return Err(Refusal::new(
            "secret_mount_forbidden",
            format!(
                "{} is under the key store, which a session or companion may never mount",
                host.display()
            ),
        ));
    }
    if host == settings.docker_socket {
        return Err(Refusal::new(
            "mount_not_allowed",
            format!(
                "{} is the Docker socket, which a session or companion may never mount",
                host.display()
            ),
        ));
    }
    if !session_host_allowed(settings, host, helper) {
        return Err(Refusal::new(
            "mount_not_allowed",
            format!(
                "{} is outside the machine's data root and projects root, so it may not be bound into a session",
                host.display()
            ),
        ));
    }
    Ok(())
}

/// Check one configured Pi resource source: the exact path this machine lists for its kind and index, and never
/// the key store or the Docker socket (ADR-0215).
///
/// The source is resolved by the host Docker daemon, which may see host paths this broker container does not, so
/// existence is not checked here: the broker composes `--mount` so a missing source fails the create.
pub fn validate_resource_source(
    settings: &Settings,
    source: &ResourceSource,
) -> Result<(), Refusal> {
    if !clean_absolute(&source.host) {
        return Err(Refusal::new(
            "mount_not_allowed",
            format!(
                "{} is not an absolute resource path without `..`, so it may not be bound into a session",
                source.host.display()
            ),
        ));
    }
    if is_secret_path(settings, &source.host) {
        return Err(Refusal::new(
            "secret_mount_forbidden",
            format!(
                "{} is under the key store, which a session or companion may never mount",
                source.host.display()
            ),
        ));
    }
    if source.host == settings.docker_socket {
        return Err(Refusal::new(
            "mount_not_allowed",
            format!(
                "{} is the Docker socket, which a session or companion may never mount",
                source.host.display()
            ),
        ));
    }
    let configured = match source.kind {
        ResourceKind::Skill => &settings.config.agent.skill_dirs,
        ResourceKind::Prompt => &settings.config.agent.prompt_dirs,
    };
    if configured.get(source.index) != Some(&source.host) {
        let (kind, key) = match source.kind {
            ResourceKind::Skill => ("skill", "agent.skill_dirs"),
            ResourceKind::Prompt => ("prompt", "agent.prompt_dirs"),
        };
        return Err(Refusal::new(
            "mount_not_allowed",
            format!(
                "{} is not the {kind} resource source at index {} of `{key}`, so it may not be bound into a session",
                source.host.display(),
                source.index
            ),
        ));
    }
    Ok(())
}

/// Check one requested mount destination: absolute, clean and not the container root.
pub fn validate_destination(at: &Path) -> Result<(), Refusal> {
    if !clean_absolute(at) || at == Path::new("/") {
        return Err(Refusal::new(
            "mount_not_allowed",
            format!(
                "{} is not a clean absolute container path below `/`",
                at.display()
            ),
        ));
    }
    Ok(())
}
