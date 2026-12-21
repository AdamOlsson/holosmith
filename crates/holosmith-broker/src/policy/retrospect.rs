//! Policy for one Retrospective container: fixed host paths, mount whitelist checks and key-proxy availability.
//!
//! Every path is derived from [`Settings`] and the shared `holosmith_core::retrospect` names; a request carries
//! nothing, so no caller can widen the mounts or the command.

use std::path::{Path, PathBuf};

use holosmith_core::retrospect;

use crate::policy::mounts_whitelist::{validate_destination, validate_session_source};
use crate::settings::Settings;

use super::Refusal;

/// The host paths one Retrospective container mounts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPaths {
    pub repo: PathBuf,
    pub archive: PathBuf,
    pub out: PathBuf,
    pub reports: PathBuf,
}

/// Validate the three source roots and derive every host path from the machine's settings.
pub fn validate(settings: &Settings) -> Result<ResolvedPaths, Refusal> {
    let repo = retrospect::repo(&settings.config.projects_root);
    if !repo.is_dir() {
        return Err(Refusal::new(
            "retrospect_checkout_missing",
            format!(
                "the Holosmith checkout {} is not a directory, so a Retrospective has no repository to read: \
                 place the Holosmith project there and try again",
                repo.display()
            ),
        ));
    }
    let archive = retrospect::corpus_root(&settings.config.data_root);
    if !archive.is_dir() {
        return Err(Refusal::new(
            "retrospect_archive_missing",
            format!(
                "the archived session corpus {} is not a directory, so a Retrospective has nothing to read: \
                 delete a Holosmith session to create it and try again",
                archive.display()
            ),
        ));
    }
    let out = retrospect::out_dir(&settings.config.data_root);
    let reports = retrospect::reports_snapshot(&settings.config.data_root);
    for (path, label) in [(&out, "output"), (&reports, "reports")] {
        if !path.is_dir() {
            return Err(Refusal::new(
                "mount_missing",
                format!(
                    "the Retrospective {label} staging directory {} is not there: the controller creates it \
                     before launching the container",
                    path.display()
                ),
            ));
        }
    }

    // Destinations are fixed constants below `/`; sources go through the session mount whitelist so a symlink
    // escape, the secrets directory or the host Docker socket is refused before any Docker call.
    for at in [
        retrospect::REPO_AT,
        retrospect::ARCHIVE_AT,
        retrospect::REPORTS_AT,
        retrospect::OUT_AT,
    ] {
        validate_destination(Path::new(at))?;
    }
    for source in [&repo, &archive, &reports, &out] {
        validate_session_source(settings, source, None)?;
    }

    Ok(ResolvedPaths {
        repo,
        archive,
        out,
        reports,
    })
}

/// Refuse when the machine's `key-proxy` container is not running, in the same wording family as a session's
/// proxy attachment.
pub fn check_key_proxy(exists: bool, running: bool) -> Result<(), Refusal> {
    if exists && running {
        return Ok(());
    }
    let name = crate::proxies::KEY_PROXY_NAME;
    let alias = crate::proxies::KEY_PROXY_ALIAS;
    Err(Refusal::new(
        "proxy_unavailable",
        format!(
            "the key proxy container {name} (service and alias {alias}) must be running before a Retrospective \
             can attach to its network: start the key-proxy Compose service and try again"
        ),
    ))
}
