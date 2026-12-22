//! Shared fixed values and paths for a **Retrospective**: an operator-triggered analysis of Holosmith's
//! archived session files (ADR-0211).
//!
//! Both roles read these constants: the controller composes staging paths and reports under the data root,
//! and the broker derives the host paths it mounts and validates them against the same names. One spelling
//! for both roles keeps the staged prompt, report, coverage ledger and container paths from drifting.

use std::path::{Path, PathBuf};

/// The one project whose archive a Retrospective reads.
pub const PROJECT: &str = "holosmith";
/// The fixed container name.
pub const CONTAINER_NAME: &str = "retrospect";
/// The fixed private network name.
pub const NETWORK_NAME: &str = "retrospect-network";
/// The `keys.toml` `[sessions]` id for the Retrospective's dummy provider key.
pub const KEY_ID: &str = "retrospective";

/// Where the Holosmith repository is mounted read-only inside the container.
pub const REPO_AT: &str = "/holosmith";
/// Where the `holosmith` project's archive is mounted read-only inside the container.
pub const ARCHIVE_AT: &str = "/archive/holosmith";
/// Where the current reports snapshot is mounted read-only inside the container.
pub const REPORTS_AT: &str = "/retrospect";
/// The one writable directory inside the container.
pub const OUT_AT: &str = "/out";
/// The container's working directory.
pub const WORKDIR: &str = "/out";
/// The Retrospective's pi-home inside the container.
pub const PI_HOME_AT: &str = "/out/pi-home";
/// The rendered prompt file's name under `/out`.
pub const PROMPT_FILE: &str = "PROMPT.md";
/// The report file's name under `/out`.
pub const REPORT_FILE: &str = "report.md";
/// The coverage sidecar's name under `/out`; also the ledger's filename under `<data>/retrospect/`.
pub const COVERAGE_FILE: &str = "coverage.json";

/// The fixed provider the Retrospective spends through the key proxy.
pub const PROVIDER: &str = "opencode-go";
/// The fixed model id within [`PROVIDER`].
pub const MODEL_ID: &str = "deepseek-v4.1-flash";
/// The full `provider/model` spelling pi receives.
pub const MODEL: &str = "opencode-go/deepseek-v4.1-flash";
/// The fixed thinking level.
pub const THINKING: &str = "high";

/// The directory under the data root: `<data>/retrospect`.
pub const DIR: &str = "retrospect";
/// The one run's staging directory under [`DIR`].
pub const STAGING: &str = "run";
/// The archive directory under [`DIR`] for reports older than the current ten.
pub const REPORTS_ARCHIVE: &str = "archive";
/// How many current reports stay in `<data>/retrospect`.
pub const REPORTS_KEEP: usize = 10;
/// A `partial` file is retried until it has been attempted this many times in total.
pub const PARTIAL_ATTEMPT_CAP: u32 = 2;
/// The shared bound on one Retrospective container run, in seconds: twelve hours.
pub const RUN_TIMEOUT_SECS: u64 = 12 * 60 * 60;

/// `<data>/retrospect`: the Retrospective's own directory.
pub fn root(data_root: &Path) -> PathBuf {
    data_root.join(DIR)
}

/// `<data>/retrospect/run`: one run's staging directory.
pub fn staging(data_root: &Path) -> PathBuf {
    root(data_root).join(STAGING)
}

/// `<data>/retrospect/run/out`: the one writable directory mounted at `/out`.
pub fn out_dir(data_root: &Path) -> PathBuf {
    staging(data_root).join("out")
}

/// `<data>/retrospect/run/out/pi-home`: pi's agent directory for the run.
pub fn pi_home(data_root: &Path) -> PathBuf {
    out_dir(data_root).join("pi-home")
}

/// `<data>/retrospect/run/reports`: the snapshot of current reports mounted at `/retrospect`.
pub fn reports_snapshot(data_root: &Path) -> PathBuf {
    staging(data_root).join("reports")
}

/// `<data>/retrospect/coverage.json`: the coverage ledger.
pub fn ledger_path(data_root: &Path) -> PathBuf {
    root(data_root).join(COVERAGE_FILE)
}

/// `<data>/retrospect/archive`: archived reports past the current ten.
pub fn reports_archive(data_root: &Path) -> PathBuf {
    root(data_root).join(REPORTS_ARCHIVE)
}

/// `<data>/archive/holosmith`: the one project archive a Retrospective reads.
pub fn corpus_root(data_root: &Path) -> PathBuf {
    data_root.join("archive").join(PROJECT)
}

/// `<projects>/holosmith`: the Holosmith repository checkout, mounted read-only.
pub fn repo(projects_root: &Path) -> PathBuf {
    projects_root.join(PROJECT)
}

/// `<data>/retrospect/<stamp>.md`: one current report.
pub fn report_path(data_root: &Path, stamp: &str) -> PathBuf {
    root(data_root).join(format!("{stamp}.md"))
}

/// `<data>/retrospect/archive/<stamp>.md`: one archived report.
pub fn archived_report_path(data_root: &Path, stamp: &str) -> PathBuf {
    reports_archive(data_root).join(format!("{stamp}.md"))
}

/// Whether `stamp` is exactly `YYYYMMDDTHHMMSSZ`.
pub fn stamp_is_valid(stamp: &str) -> bool {
    let bytes = stamp.as_bytes();
    bytes.len() == 16
        && bytes[8] == b'T'
        && bytes[15] == b'Z'
        && bytes[..8].iter().all(u8::is_ascii_digit)
        && bytes[9..15].iter().all(u8::is_ascii_digit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fixed_constants_are_the_shared_contract() {
        assert_eq!(PROJECT, "holosmith");
        assert_eq!(CONTAINER_NAME, "retrospect");
        assert_eq!(NETWORK_NAME, "retrospect-network");
        assert_eq!(KEY_ID, "retrospective");
        assert_eq!(REPO_AT, "/holosmith");
        assert_eq!(ARCHIVE_AT, "/archive/holosmith");
        assert_eq!(REPORTS_AT, "/retrospect");
        assert_eq!(OUT_AT, "/out");
        assert_eq!(WORKDIR, "/out");
        assert_eq!(PI_HOME_AT, "/out/pi-home");
        assert_eq!(MODEL, format!("{PROVIDER}/{MODEL_ID}"));
        assert_eq!(THINKING, "high");
        assert_eq!(REPORTS_KEEP, 10);
        assert_eq!(PARTIAL_ATTEMPT_CAP, 2);
        assert_eq!(RUN_TIMEOUT_SECS, 12 * 60 * 60);
    }

    #[test]
    fn the_path_helpers_compose_under_the_shared_roots() {
        let data = Path::new("/var/lib/holosmith/data");
        let projects = Path::new("/var/lib/holosmith/projects");
        assert_eq!(root(data), data.join("retrospect"));
        assert_eq!(staging(data), data.join("retrospect/run"));
        assert_eq!(out_dir(data), data.join("retrospect/run/out"));
        assert_eq!(pi_home(data), data.join("retrospect/run/out/pi-home"));
        assert_eq!(reports_snapshot(data), data.join("retrospect/run/reports"));
        assert_eq!(ledger_path(data), data.join("retrospect/coverage.json"));
        assert_eq!(reports_archive(data), data.join("retrospect/archive"));
        assert_eq!(corpus_root(data), data.join("archive/holosmith"));
        assert_eq!(repo(projects), projects.join("holosmith"));
        assert_eq!(
            report_path(data, "20261222T101500Z"),
            data.join("retrospect/20261222T101500Z.md")
        );
        assert_eq!(
            archived_report_path(data, "20261222T101500Z"),
            data.join("retrospect/archive/20261222T101500Z.md")
        );
    }

    #[test]
    fn a_stamp_is_exactly_sixteen_characters_of_utc_time() {
        assert!(stamp_is_valid("20261222T101500Z"));
        assert!(stamp_is_valid("19700101T000000Z"));
        for bad in [
            "",
            "20261222T101500",
            "20261222T101500ZZ",
            "2026122T101500Z",
            "20261222t101500Z",
            "20261222T10150aZ",
            "20261222T101500z",
            "2026-12-22T10:15:00Z",
            "../../etc/passwd",
            "20261222T101500/",
        ] {
            assert!(!stamp_is_valid(bad), "{bad:?} must not be a valid stamp");
        }
    }
}
