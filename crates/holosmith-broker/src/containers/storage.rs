//! Trusted helper-container arguments for a session's broker-owned Docker storage.
//!
//! `session-init` runs the inner daemon as root-in-userns, so `<data>/sessions/<id>/docker` can hold host-root-owned
//! entries the controller's host user cannot delete. The broker is the Docker seam and owns the cleanup: one
//! network-free, non-privileged root helper mounts the session directory and removes only its `docker` child.

use std::path::Path;

/// The argv for the trusted storage cleanup container, without the host's `-H` prefix.
///
/// The helper is not the session: it runs with the base image (which every project recipe extends), no network, no
/// host socket, `--user 0:0` so it can remove files the inner daemon wrote as root, only `DAC_OVERRIDE` so it can
/// unlink `docker` from the host-user-owned session directory, and `no-new-privileges`. Its whole command is the
/// fixed `rm -rf /cleanup/docker`; nothing a session wrote is executed.
pub fn cleanup_run_args(image: &str, session_dir: &Path) -> Vec<String> {
    vec![
        "run".to_string(),
        "--rm".to_string(),
        "--network".to_string(),
        "none".to_string(),
        "--user".to_string(),
        "0:0".to_string(),
        "--cap-drop".to_string(),
        "ALL".to_string(),
        "--cap-add".to_string(),
        "DAC_OVERRIDE".to_string(),
        "--security-opt".to_string(),
        "no-new-privileges".to_string(),
        "--entrypoint".to_string(),
        "rm".to_string(),
        "-v".to_string(),
        format!("{}:/cleanup", session_dir.display()),
        image.to_string(),
        "-rf".to_string(),
        "/cleanup/docker".to_string(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_mounts_only_the_session_directory_and_removes_only_docker() {
        let arguments = cleanup_run_args("holosmith-base:test", Path::new("/data/sessions/abc"));
        let joined = arguments.join(" ");
        assert!(joined.contains("--network none"), "{joined}");
        assert!(joined.contains("--user 0:0"), "{joined}");
        assert!(joined.contains("--cap-drop ALL"), "{joined}");
        assert!(joined.contains("--cap-add DAC_OVERRIDE"), "{joined}");
        assert!(
            joined.contains("--security-opt no-new-privileges"),
            "{joined}"
        );
        assert!(joined.contains("--entrypoint rm"), "{joined}");
        assert!(
            joined.contains("-v /data/sessions/abc:/cleanup"),
            "{joined}"
        );
        assert!(
            joined.ends_with("holosmith-base:test -rf /cleanup/docker"),
            "{joined}"
        );
        assert!(!joined.contains("--privileged"), "{joined}");
    }
}
