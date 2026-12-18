//! Host checks and process adapters shared by the CLI's doctor command.
//!
//! One [`Process`] seam wraps every host program a doctor check spawns; [`HostChecks`] answers the Compose plugin
//! question over it. Runtime and device catalogues stay on the doctor's `Machine` seam, which is where their
//! fixtures and host answers already live.

pub mod compose;
pub mod process;

use std::path::PathBuf;
use std::sync::Arc;

use crate::preflight::{Check, Finding};

use process::{Process, RealProcess};

/// The host's Compose question, over one process seam.
#[derive(Clone)]
pub struct HostChecks {
    process: Arc<dyn Process>,
    docker: PathBuf,
}

impl std::fmt::Debug for HostChecks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostChecks")
            .field("docker", &self.docker)
            .finish_non_exhaustive()
    }
}

impl Default for HostChecks {
    fn default() -> Self {
        Self::real()
    }
}

impl HostChecks {
    /// The production adapter: real programs from `PATH`.
    pub fn real() -> Self {
        Self {
            process: Arc::new(RealProcess),
            docker: PathBuf::from("docker"),
        }
    }

    /// A stand-in process, for tests and for a gate's shims.
    pub fn with_process(process: Arc<dyn Process>) -> Self {
        Self {
            process,
            docker: PathBuf::from("docker"),
        }
    }

    /// The Compose plugin question (`docker compose version`).
    pub fn compose(&self) -> Finding {
        match compose::check(self.process.as_ref(), &self.docker) {
            Ok(sentence) => Finding::pass(Check::Compose, sentence),
            Err(sentence) => Finding::fail(Check::Compose, sentence),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::host::process::{Output, Scripted};

    #[test]
    fn host_checks_reads_compose_through_one_process_seam() {
        let process = Scripted::new(|program: &Path, arguments: &[String]| {
            assert_eq!(program, Path::new("docker"));
            let words = arguments.join(" ");
            if words.contains("compose") {
                Ok(Output {
                    status: 0,
                    stdout: "Docker Compose version v5.6.1\n".to_string(),
                    stderr: String::new(),
                })
            } else {
                Ok(Output {
                    status: 1,
                    stdout: String::new(),
                    stderr: "unexpected".to_string(),
                })
            }
        });
        let checks = HostChecks::with_process(Arc::new(process));
        assert!(matches!(
            checks.compose().outcome,
            crate::preflight::Outcome::Pass
        ));
    }

    #[test]
    fn a_missing_compose_plugin_is_a_failure_naming_the_fix() {
        let checks = HostChecks::with_process(Arc::new(Scripted::new(|_, _| {
            Ok(Output {
                status: 1,
                stdout: String::new(),
                stderr: "docker: 'compose' is not a docker command.".to_string(),
            })
        })));
        let finding = checks.compose();
        assert!(finding.is_failure(), "{finding}");
        assert!(
            finding.sentence.contains("Docker Compose plugin"),
            "{finding}"
        );
    }
}
