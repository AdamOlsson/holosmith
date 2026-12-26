//! Doctor's check of the machine's configured Pi resource directories (ADR-0215).
//!
//! A configured path under the data root or projects root is visible here and is checked as a directory (and
//! refused under the key store). An arbitrary host path is the host Docker daemon's to resolve: the controller and
//! broker cannot see it, so the line is unknown rather than a guess.

use super::{Check, Finding};
use crate::config::Config;

/// One finding per configured source in `[agent] skill_dirs` and `[agent] prompt_dirs`.
pub fn findings(config: &Config) -> Vec<Finding> {
    let secrets = config.data_root.join("secrets");
    let mut findings = Vec::new();
    for (key, dirs) in [
        ("agent.skill_dirs", config.agent.skill_dirs.as_slice()),
        ("agent.prompt_dirs", config.agent.prompt_dirs.as_slice()),
    ] {
        for dir in dirs {
            let visible =
                dir.starts_with(&config.data_root) || dir.starts_with(&config.projects_root);
            if !visible {
                findings.push(Finding::unknown(
                    Check::Resource,
                    format!(
                        "{key} names {}, which is outside the data root and projects root, so this check cannot see it: the host Docker daemon mounts it with `--mount` and fails a session create if it is missing",
                        dir.display()
                    ),
                ));
            } else if dir.starts_with(&secrets) {
                findings.push(Finding::fail(
                    Check::Resource,
                    format!(
                        "{key} names {}, which is under the key store and may never be mounted into a session",
                        dir.display()
                    ),
                ));
            } else if dir.is_dir() {
                findings.push(Finding::pass(
                    Check::Resource,
                    format!(
                        "{key} names {}, a directory this machine can see",
                        dir.display()
                    ),
                ));
            } else {
                findings.push(Finding::fail(
                    Check::Resource,
                    format!(
                        "{key} names {}, which is not a directory this machine can see",
                        dir.display()
                    ),
                ));
            }
        }
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preflight::Outcome;
    use std::path::PathBuf;

    #[test]
    fn configured_resources_are_visible_checked_unknown_or_refused() {
        let root =
            std::env::temp_dir().join(format!("holosmith-doctor-resources-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("data");
        let projects = root.join("projects");
        std::fs::create_dir_all(data.join("skills")).expect("visible skill dir");
        std::fs::create_dir_all(&projects).expect("projects root");
        let config = Config {
            data_root: data.clone(),
            projects_root: projects.clone(),
            agent: holosmith_core::config::Agent {
                skill_dirs: vec![
                    PathBuf::from("/host/skills"),
                    data.join("skills"),
                    data.join("missing"),
                    data.join("secrets"),
                ],
                prompt_dirs: vec![projects.join("prompts")],
                ..holosmith_core::config::Agent::default()
            },
            ..Config::default()
        };
        let findings = findings(&config);
        assert_eq!(findings.len(), 5);
        assert_eq!(findings[0].outcome, Outcome::Unknown);
        assert!(findings[0].sentence.contains("/host/skills"));
        assert_eq!(findings[1].outcome, Outcome::Pass);
        assert_eq!(findings[2].outcome, Outcome::Fail);
        assert!(findings[2].sentence.contains("not a directory"));
        assert_eq!(findings[3].outcome, Outcome::Fail);
        assert!(findings[3].sentence.contains("key store"));
        assert_eq!(findings[4].outcome, Outcome::Fail);
        let _ = std::fs::remove_dir_all(&root);
    }
}
