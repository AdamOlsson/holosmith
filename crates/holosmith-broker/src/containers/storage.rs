//! Trusted helper-container arguments for a session's broker-owned Docker storage.
//!
//! `session-init` runs the inner daemon as root-in-userns, so `<data>/sessions/<id>/docker` can hold host-root-owned
//! entries the controller's host user cannot delete or measure. The broker is the Docker seam and owns both:
//! one network-free, non-privileged root helper removes only the session's `docker` child, and another mounts that
//! Docker tree read-only and reports its size with `du -sk`.

use std::path::Path;

/// The argv for the trusted storage measurement container, without the host's `-H` prefix.
///
/// The helper mounts only the validated `<data>/sessions/<id>/docker` tree, read-only at `/measure`, and runs the
/// base image's fixed `du -sk /measure`. No network, no host socket, no `--privileged`, no shell and no
/// caller-supplied command or mount: `--user 0:0` with only `DAC_OVERRIDE` lets `du` traverse root-in-userns entries
/// the controller's host user cannot read.
pub fn measure_run_args(image: &str, docker_dir: &Path) -> Vec<String> {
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
        "du".to_string(),
        "-v".to_string(),
        format!("{}:/measure:ro", docker_dir.display()),
        image.to_string(),
        "-sk".to_string(),
        "/measure".to_string(),
    ]
}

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

    #[test]
    fn measurement_mounts_only_the_docker_tree_read_only_and_runs_du() {
        let arguments = measure_run_args(
            "holosmith-base:test",
            Path::new("/data/sessions/abc/docker"),
        );
        assert_eq!(
            arguments,
            vec![
                "run",
                "--rm",
                "--network",
                "none",
                "--user",
                "0:0",
                "--cap-drop",
                "ALL",
                "--cap-add",
                "DAC_OVERRIDE",
                "--security-opt",
                "no-new-privileges",
                "--entrypoint",
                "du",
                "-v",
                "/data/sessions/abc/docker:/measure:ro",
                "holosmith-base:test",
                "-sk",
                "/measure",
            ]
        );
        let joined = arguments.join(" ");
        assert!(!joined.contains("--privileged"), "{joined}");
        assert!(!joined.contains("docker.sock"), "{joined}");
    }
}
