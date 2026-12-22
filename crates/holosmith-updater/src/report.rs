//! The persisted report and deployment shapes, and the pure terminal transitions that build a report.

use std::fs;
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::paths;

/// The status `report.json` carries for one update.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Running,
    Succeeded,
    Failed,
    RolledBack,
}

/// The update report; every key is always serialized, with `null` for absent values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub status: Status,
    pub commit: Option<String>,
    pub previous_commit: Option<String>,
    pub started_at: u64,
    pub finished_at: Option<u64>,
    pub message: String,
}

/// The recorded successful deployment; `deployment.json` holds only this.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deployment {
    pub commit: String,
}

impl Report {
    /// The in-progress report written after `master` resolves and before anything is built.
    pub fn running(commit: String, previous_commit: Option<String>, started_at: u64) -> Self {
        let message = format!("updating to {}", short(&commit));
        Self {
            status: Status::Running,
            commit: Some(commit),
            previous_commit,
            started_at,
            finished_at: None,
            message,
        }
    }
}

/// A finished run's verdict, from which the exact status and message are derived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Conclusion {
    AlreadyCurrent {
        commit: String,
    },
    Succeeded {
        commit: String,
        previous: Option<String>,
    },
    Failed {
        commit: Option<String>,
        previous: Option<String>,
        reason: String,
    },
    NoPreviousState {
        commit: String,
        reason: String,
    },
    RolledBack {
        commit: String,
        previous: String,
        reason: String,
    },
    RollbackFailed {
        commit: String,
        previous: String,
        reason: String,
        rollback_reason: String,
    },
}

impl Conclusion {
    pub(crate) fn report(self, started_at: u64, finished_at: u64) -> Report {
        match self {
            Self::AlreadyCurrent { commit } => Report {
                status: Status::Succeeded,
                message: format!("already at {}", short(&commit)),
                previous_commit: Some(commit.clone()),
                commit: Some(commit),
                started_at,
                finished_at: Some(finished_at),
            },
            Self::Succeeded { commit, previous } => Report {
                status: Status::Succeeded,
                message: format!("updated to {}", short(&commit)),
                commit: Some(commit),
                previous_commit: previous,
                started_at,
                finished_at: Some(finished_at),
            },
            Self::Failed {
                commit,
                previous,
                reason,
            } => {
                let message = match &commit {
                    Some(commit) => {
                        format!("update to {} failed: {reason}", short(commit))
                    }
                    None => reason,
                };
                Report {
                    status: Status::Failed,
                    commit,
                    previous_commit: previous,
                    started_at,
                    finished_at: Some(finished_at),
                    message,
                }
            }
            Self::NoPreviousState { commit, reason } => Report {
                status: Status::Failed,
                message: format!(
                    "update to {} failed: {reason}; there is no previous deployment state to roll back to",
                    short(&commit)
                ),
                previous_commit: None,
                commit: Some(commit),
                started_at,
                finished_at: Some(finished_at),
            },
            Self::RolledBack {
                commit,
                previous,
                reason,
            } => Report {
                status: Status::RolledBack,
                message: format!(
                    "update to {} failed: {reason}; rolled back to {}",
                    short(&commit),
                    short(&previous)
                ),
                commit: Some(commit),
                previous_commit: Some(previous),
                started_at,
                finished_at: Some(finished_at),
            },
            Self::RollbackFailed {
                commit,
                previous,
                reason,
                rollback_reason,
            } => Report {
                status: Status::Failed,
                message: format!(
                    "update to {} failed: {reason}; rollback to {} failed: {rollback_reason}",
                    short(&commit),
                    short(&previous)
                ),
                commit: Some(commit),
                previous_commit: Some(previous),
                started_at,
                finished_at: Some(finished_at),
            },
        }
    }
}

/// The first seven characters of a commit, or all of it when shorter.
pub(crate) fn short(commit: &str) -> String {
    commit.chars().take(7).collect()
}

/// Whether `commit` is a full git commit id: 40 hexadecimal characters (SHA-1) or 64 (SHA-256), with no surrounding
/// whitespace.
pub(crate) fn is_full_commit(commit: &str) -> bool {
    (commit.len() == 40 || commit.len() == 64)
        && commit.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Whole Unix seconds from the wall clock.
pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Read `deployment.json`: absent is `Ok(None)`, while unreadable, malformed or empty-commit state is an error naming
/// the file so no update builds on state that cannot be trusted.
pub fn read_deployment(update_dir: &Path) -> Result<Option<Deployment>, String> {
    let path = paths::deployment_path(update_dir);
    let content = match fs::read_to_string(&path) {
        Ok(content) => content,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "cannot read the deployment state at {}: {error}",
                path.display()
            ));
        }
    };
    let deployment: Deployment = serde_json::from_str(&content).map_err(|error| {
        format!(
            "cannot parse the deployment state at {}: {error}",
            path.display()
        )
    })?;
    if deployment.commit.trim().is_empty() {
        return Err(format!(
            "the deployment state at {} has no commit",
            path.display()
        ));
    }
    if deployment.commit.trim() != deployment.commit {
        return Err(format!(
            "the deployment state at {} has a commit with surrounding whitespace",
            path.display()
        ));
    }
    if !is_full_commit(&deployment.commit) {
        return Err(format!(
            "the deployment state at {} has commit `{}`: expected a full 40- or 64-character hexadecimal commit",
            path.display(),
            deployment.commit
        ));
    }
    Ok(Some(deployment))
}

/// Atomically replace `report.json` with `report`.
pub fn write_report(update_dir: &Path, report: &Report) -> Result<(), String> {
    let path = paths::report_path(update_dir);
    write_atomic(&path, report)
}

/// Atomically replace `deployment.json` with `deployment`.
pub fn write_deployment(update_dir: &Path, deployment: &Deployment) -> Result<(), String> {
    let path = paths::deployment_path(update_dir);
    write_atomic(&path, deployment)
}

fn write_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let mut json = serde_json::to_string_pretty(value).map_err(|error| {
        format!(
            "cannot encode the updater state for {}: {error}",
            path.display()
        )
    })?;
    json.push('\n');
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("state");
    let temp = parent.join(format!(".{name}.tmp.{}", std::process::id()));
    let written = fs::write(&temp, json).and_then(|()| fs::rename(&temp, path));
    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        return Err(format!("cannot write {}: {error}", path.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "hs-updater-report-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("temp dir");
        path
    }

    #[test]
    fn every_conclusion_has_the_exact_status_message_and_fields() {
        let long = "0123456789abcdef0123456789abcdef01234567";
        let short_long = "0123456";
        let previous = "fedcba9876543210fedcba9876543210fedcba98";

        let report = Conclusion::AlreadyCurrent {
            commit: long.to_string(),
        }
        .report(100, 110);
        assert_eq!(report.status, Status::Succeeded);
        assert_eq!(report.message, format!("already at {short_long}"));
        assert_eq!(report.commit.as_deref(), Some(long));
        assert_eq!(report.previous_commit.as_deref(), Some(long));
        assert_eq!(report.finished_at, Some(110));

        let report = Conclusion::Succeeded {
            commit: long.to_string(),
            previous: None,
        }
        .report(100, 110);
        assert_eq!(report.status, Status::Succeeded);
        assert_eq!(report.message, format!("updated to {short_long}"));
        assert_eq!(report.commit.as_deref(), Some(long));
        assert_eq!(report.previous_commit, None);

        let report = Conclusion::Succeeded {
            commit: long.to_string(),
            previous: Some(previous.to_string()),
        }
        .report(100, 110);
        assert_eq!(report.previous_commit.as_deref(), Some(previous));

        let report = Conclusion::Failed {
            commit: Some(long.to_string()),
            previous: Some(previous.to_string()),
            reason: "boom".to_string(),
        }
        .report(100, 110);
        assert_eq!(report.status, Status::Failed);
        assert_eq!(
            report.message,
            format!("update to {short_long} failed: boom")
        );
        assert_eq!(report.commit.as_deref(), Some(long));
        assert_eq!(report.previous_commit.as_deref(), Some(previous));

        let report = Conclusion::Failed {
            commit: None,
            previous: None,
            reason: "refs/heads/master is missing".to_string(),
        }
        .report(100, 110);
        assert_eq!(report.status, Status::Failed);
        assert_eq!(report.message, "refs/heads/master is missing");
        assert_eq!(report.commit, None);
        assert_eq!(report.previous_commit, None);

        let report = Conclusion::NoPreviousState {
            commit: long.to_string(),
            reason: "boom".to_string(),
        }
        .report(100, 110);
        assert_eq!(report.status, Status::Failed);
        assert_eq!(
            report.message,
            format!(
                "update to {short_long} failed: boom; there is no previous deployment state to roll back to"
            )
        );
        assert_eq!(report.previous_commit, None);

        let report = Conclusion::RolledBack {
            commit: long.to_string(),
            previous: previous.to_string(),
            reason: "boom".to_string(),
        }
        .report(100, 110);
        assert_eq!(report.status, Status::RolledBack);
        assert_eq!(
            report.message,
            format!(
                "update to {short_long} failed: boom; rolled back to {}",
                &previous[..7]
            )
        );
        assert_eq!(report.previous_commit.as_deref(), Some(previous));

        let report = Conclusion::RollbackFailed {
            commit: long.to_string(),
            previous: previous.to_string(),
            reason: "boom".to_string(),
            rollback_reason: "rollback broke".to_string(),
        }
        .report(100, 110);
        assert_eq!(report.status, Status::Failed);
        assert_eq!(
            report.message,
            format!(
                "update to {short_long} failed: boom; rollback to {} failed: rollback broke",
                &previous[..7]
            )
        );
        assert_eq!(report.commit.as_deref(), Some(long));
        assert_eq!(report.previous_commit.as_deref(), Some(previous));
    }

    #[test]
    fn short_keeps_short_values_whole() {
        assert_eq!(short("abc"), "abc");
        assert_eq!(short("abcdefg"), "abcdefg");
        assert_eq!(short("abcdefgh"), "abcdefg");
    }

    #[test]
    fn full_commit_requires_40_or_64_hex_without_whitespace() {
        assert!(is_full_commit(&"a".repeat(40)));
        assert!(is_full_commit("0123456789abcdef0123456789abcdef01234567"));
        assert!(is_full_commit(&"0123456789abcdef".repeat(4)));
        assert!(is_full_commit(&"A".repeat(64)));
        assert!(!is_full_commit(""));
        assert!(!is_full_commit("abc1234"));
        assert!(!is_full_commit(&format!(" {}", "a".repeat(40))));
        assert!(!is_full_commit(&format!("{} ", "a".repeat(40))));
        assert!(!is_full_commit(&format!("{}\n", "a".repeat(40))));
        assert!(!is_full_commit(&"g".repeat(40)));
        assert!(!is_full_commit(&"a".repeat(39)));
        assert!(!is_full_commit(&"a".repeat(41)));
        assert!(!is_full_commit(&"a".repeat(63)));
        assert!(!is_full_commit(&"a".repeat(65)));
    }

    #[test]
    fn report_json_serializes_every_key_and_null_fields() {
        let report = Report {
            status: Status::Running,
            commit: Some("abc1234".to_string()),
            previous_commit: None,
            started_at: 1,
            finished_at: None,
            message: "updating to abc1234".to_string(),
        };
        let json = serde_json::to_string_pretty(&report).expect("json");
        assert_eq!(
            json,
            "{\n  \"status\": \"running\",\n  \"commit\": \"abc1234\",\n  \"previous_commit\": null,\n  \"started_at\": 1,\n  \"finished_at\": null,\n  \"message\": \"updating to abc1234\"\n}"
        );
        let back: Report = serde_json::from_str(&json).expect("round trip");
        assert_eq!(back, report);

        for (status, word) in [
            (Status::Running, "running"),
            (Status::Succeeded, "succeeded"),
            (Status::Failed, "failed"),
            (Status::RolledBack, "rolled_back"),
        ] {
            let value = serde_json::to_value(status).expect("status json");
            assert_eq!(value, serde_json::Value::String(word.to_string()));
        }
    }

    #[test]
    fn running_report_is_unfinished_and_names_the_short_commit() {
        let report = Report::running(
            "0123456789abcdef".to_string(),
            Some("fedcba9876543210".to_string()),
            42,
        );
        assert_eq!(report.status, Status::Running);
        assert_eq!(report.message, "updating to 0123456");
        assert_eq!(report.finished_at, None);
        assert_eq!(report.started_at, 42);
        assert_eq!(report.previous_commit.as_deref(), Some("fedcba9876543210"));
    }

    #[test]
    fn deployment_round_trip_and_malformed_states_are_refused() {
        let dir = temp_dir("deployment");
        assert_eq!(read_deployment(&dir).expect("missing"), None);

        let commit = "0123456789abcdef0123456789abcdef01234567";
        write_deployment(
            &dir,
            &Deployment {
                commit: commit.to_string(),
            },
        )
        .expect("write deployment");
        let raw = fs::read_to_string(paths::deployment_path(&dir)).expect("deployment file");
        assert_eq!(raw, format!("{{\n  \"commit\": \"{commit}\"\n}}\n"));
        assert_eq!(
            read_deployment(&dir).expect("read deployment"),
            Some(Deployment {
                commit: commit.to_string()
            })
        );

        let sha256 = "0123456789abcdef".repeat(4);
        fs::write(
            paths::deployment_path(&dir),
            format!("{{\"commit\": \"{sha256}\"}}"),
        )
        .expect("sha256 commit");
        assert_eq!(
            read_deployment(&dir).expect("read sha256 deployment"),
            Some(Deployment { commit: sha256 })
        );

        fs::write(paths::deployment_path(&dir), "{ not json").expect("corrupt");
        let error = read_deployment(&dir).expect_err("malformed");
        assert!(error.contains("deployment.json"), "{error}");

        fs::write(paths::deployment_path(&dir), "{\"commit\": \"  \"}").expect("empty commit");
        let error = read_deployment(&dir).expect_err("empty commit");
        assert!(error.contains("deployment.json"), "{error}");
        assert!(error.contains("has no commit"), "{error}");

        fs::write(paths::deployment_path(&dir), "{}").expect("missing commit");
        let error = read_deployment(&dir).expect_err("missing commit");
        assert!(error.contains("deployment.json"), "{error}");

        for commit in [
            format!(" {commit}"),
            format!("{commit} "),
            format!("\\t{commit}\\n"),
        ] {
            fs::write(
                paths::deployment_path(&dir),
                format!("{{\"commit\": \"{commit}\"}}"),
            )
            .expect("whitespace commit");
            let error = read_deployment(&dir).expect_err("surrounding whitespace");
            assert!(error.contains("deployment.json"), "{error}");
            assert!(error.contains("surrounding whitespace"), "{error}");
        }

        for commit in [
            "abc1234".to_string(),
            "not-a-commit".to_string(),
            "g".repeat(40),
            "a".repeat(39),
        ] {
            fs::write(
                paths::deployment_path(&dir),
                format!("{{\"commit\": \"{commit}\"}}"),
            )
            .expect("invalid commit");
            let error = read_deployment(&dir).expect_err("invalid commit");
            assert!(error.contains("deployment.json"), "{error}");
            assert!(
                error.contains("expected a full 40- or 64-character hexadecimal commit"),
                "{error}"
            );
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_replaces_a_file_and_leaves_no_temp_file() {
        let dir = temp_dir("atomic");
        let first = Report {
            status: Status::Succeeded,
            commit: Some("aaaaaaa".to_string()),
            previous_commit: None,
            started_at: 1,
            finished_at: Some(2),
            message: "updated to aaaaaaa".to_string(),
        };
        write_report(&dir, &first).expect("first write");
        assert_eq!(
            fs::read_to_string(paths::report_path(&dir)).expect("report"),
            format!("{}\n", serde_json::to_string_pretty(&first).expect("json"))
        );

        let second = Report {
            status: Status::Failed,
            commit: None,
            previous_commit: None,
            started_at: 3,
            finished_at: Some(4),
            message: "failed".to_string(),
        };
        write_report(&dir, &second).expect("replace");
        let raw = fs::read_to_string(paths::report_path(&dir)).expect("report");
        let parsed: Report = serde_json::from_str(&raw).expect("valid json");
        assert_eq!(parsed, second);
        for entry in fs::read_dir(&dir).expect("read dir") {
            let entry = entry.expect("entry");
            let name = entry.file_name();
            assert_eq!(name, "report.json", "no temp file left behind");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn timestamps_are_whole_unix_seconds() {
        let now = now_unix();
        assert!(now > 1_600_000_000, "now={now}");
    }
}
