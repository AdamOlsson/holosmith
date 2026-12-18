//! The one mount whitelist: which host paths a broker-owned container may bind.
//!
//! Session and companion containers see only the machine's two roots (plus the session helper file for sessions) and
//! never the secrets directory or Docker's socket.

use std::path::{Component, Path};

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
