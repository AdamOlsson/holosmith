//! The exact Docker CLI argument vectors and the answers the updater reads from them.

use std::path::Path;

use crate::command;
use crate::config::ComposeOverlay;
use crate::log;
use crate::paths;
use crate::run::Settings;

pub(crate) fn updater_build_args() -> &'static [&'static str] {
    &["compose", "--profile", "updater", "build", "updater"]
}

pub(crate) fn up_args(overlay: ComposeOverlay) -> &'static [&'static str] {
    match overlay {
        ComposeOverlay::None => &[
            "compose",
            "up",
            "-d",
            "--build",
            "--wait",
            "--wait-timeout",
            paths::WAIT_TIMEOUT,
        ],
        ComposeOverlay::Vulkan => &[
            "compose",
            "-f",
            paths::COMPOSE_FILE,
            "-f",
            paths::VULKAN_OVERLAY,
            "up",
            "-d",
            "--build",
            "--wait",
            "--wait-timeout",
            paths::WAIT_TIMEOUT,
        ],
        ComposeOverlay::Rocm => &[
            "compose",
            "-f",
            paths::COMPOSE_FILE,
            "-f",
            paths::ROCM_OVERLAY,
            "up",
            "-d",
            "--build",
            "--wait",
            "--wait-timeout",
            paths::WAIT_TIMEOUT,
        ],
    }
}

pub(crate) fn controller_id_args() -> &'static [&'static str] {
    &["inspect", "--format", "{{.Id}}", "controller"]
}

pub(crate) fn health_args(service: &str) -> [&str; 4] {
    ["inspect", "--format", "{{.State.Health.Status}}", service]
}

pub(crate) fn logs_args() -> &'static [&'static str] {
    &[
        "compose",
        "logs",
        "--no-color",
        "--tail",
        paths::LOG_TAIL_LINES,
        "controller",
        "broker",
    ]
}

pub(crate) fn parse_id(stdout: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(stdout).ok()?.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

pub(crate) fn parse_health(stdout: &[u8]) -> Result<(), String> {
    let answer = std::str::from_utf8(stdout).map(str::trim).unwrap_or("");
    if answer == "healthy" {
        Ok(())
    } else if answer.is_empty() {
        Err("no health status was reported".to_string())
    } else {
        Err(format!("health status was `{answer}` instead of `healthy`"))
    }
}

pub(crate) fn build_updater(
    settings: &Settings,
    log_path: &Path,
    tree: &Path,
) -> Result<(), String> {
    command::run_logged(
        log_path,
        "docker",
        updater_build_args(),
        tree,
        &settings.home,
        &settings.pwd,
    )
}

pub(crate) fn compose_up(
    settings: &Settings,
    log_path: &Path,
    tree: &Path,
    overlay: ComposeOverlay,
) -> Result<(), String> {
    command::run_logged(
        log_path,
        "docker",
        up_args(overlay),
        tree,
        &settings.home,
        &settings.pwd,
    )
}

pub(crate) fn controller_id(
    settings: &Settings,
    log_path: &Path,
    tree: &Path,
) -> Result<Option<String>, String> {
    let captured = command::run_captured(
        log_path,
        "docker",
        controller_id_args(),
        tree,
        &settings.home,
        &settings.pwd,
    )?;
    if !captured.status.success() {
        return Err(log::failure_reason(
            "docker",
            &captured.stderr,
            captured.status,
        ));
    }
    Ok(parse_id(&captured.stdout))
}

pub(crate) fn health(
    settings: &Settings,
    log_path: &Path,
    tree: &Path,
    service: &str,
) -> Result<(), String> {
    let args = health_args(service);
    let captured = command::run_captured(
        log_path,
        "docker",
        &args,
        tree,
        &settings.home,
        &settings.pwd,
    )
    .map_err(|reason| format!("{service} health check failed: {reason}"))?;
    if !captured.status.success() {
        let reason = log::failure_reason("docker", &captured.stderr, captured.status);
        return Err(format!("{service} health check failed: {reason}"));
    }
    parse_health(&captured.stdout)
        .map_err(|reason| format!("{service} health check failed: {reason}"))
}

pub(crate) fn compose_logs(
    settings: &Settings,
    log_path: &Path,
    tree: &Path,
) -> Result<(), String> {
    command::run_logged(
        log_path,
        "docker",
        logs_args(),
        tree,
        &settings.home,
        &settings.pwd,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argument_vectors_are_exact() {
        assert_eq!(
            updater_build_args(),
            ["compose", "--profile", "updater", "build", "updater"]
        );
        assert_eq!(
            up_args(ComposeOverlay::None),
            [
                "compose",
                "up",
                "-d",
                "--build",
                "--wait",
                "--wait-timeout",
                "120"
            ]
        );
        assert_eq!(
            up_args(ComposeOverlay::Vulkan),
            [
                "compose",
                "-f",
                "compose.yaml",
                "-f",
                "compose.vulkan.yaml",
                "up",
                "-d",
                "--build",
                "--wait",
                "--wait-timeout",
                "120"
            ]
        );
        assert_eq!(
            up_args(ComposeOverlay::Rocm),
            [
                "compose",
                "-f",
                "compose.yaml",
                "-f",
                "compose.rocm.yaml",
                "up",
                "-d",
                "--build",
                "--wait",
                "--wait-timeout",
                "120"
            ]
        );
        assert_eq!(
            controller_id_args(),
            ["inspect", "--format", "{{.Id}}", "controller"]
        );
        assert_eq!(
            health_args("controller"),
            [
                "inspect",
                "--format",
                "{{.State.Health.Status}}",
                "controller"
            ]
        );
        assert_eq!(
            health_args("broker"),
            ["inspect", "--format", "{{.State.Health.Status}}", "broker"]
        );
        assert_eq!(
            logs_args(),
            [
                "compose",
                "logs",
                "--no-color",
                "--tail",
                "200",
                "controller",
                "broker"
            ]
        );
    }

    #[test]
    fn id_parsing_trims_and_rejects_empty_or_invalid_answers() {
        assert_eq!(parse_id(b"  abc123\n"), Some("abc123".to_string()));
        assert_eq!(parse_id(b" \n\t"), None);
        assert_eq!(parse_id(b""), None);
        assert_eq!(parse_id(&[0xff, 0xfe]), None);
    }

    #[test]
    fn health_parsing_requires_exactly_healthy() {
        assert_eq!(parse_health(b"healthy\n"), Ok(()));
        assert_eq!(parse_health(b"  healthy  "), Ok(()));
        assert!(parse_health(b"unhealthy\n").is_err());
        assert!(parse_health(b"starting\n").is_err());
        assert!(parse_health(b"").is_err());
        assert!(parse_health(&[0xff]).is_err());
    }
}
