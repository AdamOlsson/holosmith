//! The host process adapter: the one place the CLI spawns a host program, and the seam tests stand in for.
//!
//! The CLI denies `unsafe` and cannot set `PATH`, so a test that needs to answer for `docker compose` or `git` either
//! writes a shim or hands in an [`Process`]. The real implementation is deliberately tiny: one `Command::new`, one
//! captured output, and no shell anywhere.

use std::path::Path;
use std::process::Command;
use std::sync::Arc;

/// One child process's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    /// The exit code, or -1 when the child was killed by a signal.
    pub status: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    /// Whether the child exited zero.
    pub fn success(&self) -> bool {
        self.status == 0
    }

    /// The first non-empty line of stderr, else stdout, else `exit <code>`.
    pub fn sentence(&self) -> String {
        self.stderr
            .lines()
            .chain(self.stdout.lines())
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("exit {}", self.status))
    }
}

/// A host process runner.
pub trait Process: Send + Sync {
    /// Run `program` with `arguments`, capturing its output. An `Err` is the spawn itself failing.
    fn run(&self, program: &Path, arguments: &[String]) -> Result<Output, String>;
}

/// The production process adapter: `Command::new(program).args(arguments).output()`.
#[derive(Debug, Clone, Copy, Default)]
pub struct RealProcess;

impl Process for RealProcess {
    fn run(&self, program: &Path, arguments: &[String]) -> Result<Output, String> {
        let output = Command::new(program)
            .args(arguments)
            .output()
            .map_err(|error| format!("`{}` could not be run ({error})", program.display()))?;
        Ok(Output {
            status: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

/// The production runner boxed for [`super::HostChecks`].
pub fn real() -> Arc<dyn Process> {
    Arc::new(RealProcess)
}

/// A process adapter that records argv and answers from a caller's closure.
pub struct Scripted<F> {
    answer: F,
}

impl<F> Scripted<F>
where
    F: Fn(&Path, &[String]) -> Result<Output, String> + Send + Sync,
{
    pub fn new(answer: F) -> Self {
        Self { answer }
    }
}

impl<F> Process for Scripted<F>
where
    F: Fn(&Path, &[String]) -> Result<Output, String> + Send + Sync,
{
    fn run(&self, program: &Path, arguments: &[String]) -> Result<Output, String> {
        (self.answer)(program, arguments)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn a_successful_child_answers_zero_with_its_two_streams() {
        let output = RealProcess
            .run(
                Path::new("/bin/sh"),
                &["-c".to_string(), "printf out; printf err >&2".to_string()],
            )
            .expect("sh runs");
        assert_eq!(output.status, 0);
        assert!(output.success());
        assert_eq!(output.stdout, "out");
        assert_eq!(output.stderr, "err");
    }

    #[test]
    fn a_missing_program_is_an_error_and_a_failed_child_is_not() {
        let missing = RealProcess
            .run(Path::new("/no/such/program"), &[])
            .expect_err("a missing program cannot spawn");
        assert!(missing.contains("could not be run"), "{missing}");
        let failed = RealProcess
            .run(
                Path::new("/bin/sh"),
                &["-c".to_string(), "echo no >&2; exit 7".to_string()],
            )
            .expect("sh runs");
        assert_eq!(failed.status, 7);
        assert!(!failed.success());
        assert_eq!(failed.sentence(), "no");
    }

    #[test]
    fn a_scripted_process_answers_without_spawning() {
        let scripted = Scripted::new(|program: &Path, args: &[String]| {
            Ok(Output {
                status: 0,
                stdout: format!("{} {}", program.display(), args.join(" ")),
                stderr: String::new(),
            })
        });
        let output = scripted
            .run(&PathBuf::from("docker"), &["compose".to_string()])
            .expect("scripted");
        assert_eq!(output.stdout, "docker compose");
    }
}
