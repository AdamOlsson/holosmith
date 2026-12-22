//! Process helpers: long commands whose output goes directly to `update.log`, and short captured queries.

use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};

use crate::log;

#[derive(Debug)]
pub(crate) struct Captured {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

fn write_header<S: AsRef<OsStr>>(log_path: &Path, program: &str, args: &[S]) -> Result<(), String> {
    log::append_line(log_path, &log::header(program, args))
}

/// Run a long command with stdout and stderr going directly to `update.log`, returning its bounded failure reason on
/// a non-zero exit or spawn failure.
pub(crate) fn run_logged<S: AsRef<OsStr>>(
    log_path: &Path,
    program: &str,
    args: &[S],
    cwd: &Path,
    home: &OsStr,
    pwd: &OsStr,
) -> Result<(), String> {
    let mut log_file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
        .map_err(|error| {
            format!(
                "cannot open the update log at {}: {error}",
                log_path.display()
            )
        })?;
    log_file
        .write_all(log::header(program, args).as_bytes())
        .and_then(|()| log_file.flush())
        .map_err(|error| {
            format!(
                "cannot write the update log at {}: {error}",
                log_path.display()
            )
        })?;
    let start = log_file.metadata().map(|meta| meta.len()).unwrap_or(0);
    let stdout = log_file.try_clone().map_err(|error| {
        format!(
            "cannot copy the update log handle at {}: {error}",
            log_path.display()
        )
    })?;
    let stderr = log_file.try_clone().map_err(|error| {
        format!(
            "cannot copy the update log handle at {}: {error}",
            log_path.display()
        )
    })?;
    let status = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env("PWD", pwd)
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr))
        .status();
    match status {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => {
            let bytes = log::read_log_tail(log_path, start);
            Err(log::failure_reason(program, &bytes, status))
        }
        Err(error) => Err(log::spawn_reason(program, &error)),
    }
}

/// Run a short query command, logging its header and capturing its output. Its failure reason is derived by the
/// caller from the bounded stderr.
pub(crate) fn run_captured<S: AsRef<OsStr>>(
    log_path: &Path,
    program: &str,
    args: &[S],
    cwd: &Path,
    home: &OsStr,
    pwd: &OsStr,
) -> Result<Captured, String> {
    write_header(log_path, program, args)?;
    let output = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env("PWD", pwd)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| log::spawn_reason(program, &error))?;
    Ok(Captured {
        status: output.status,
        stdout: output.stdout,
        stderr: output.stderr,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn temp_log(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hs-updater-command-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        dir.join("update.log")
    }

    #[test]
    fn captured_commands_write_a_header_and_report_spawn_failures() {
        let log = temp_log("spawn");
        let cwd = log.parent().expect("parent");
        let error = run_captured(
            &log,
            "holosmith-updater-absent-command",
            &["--version"],
            cwd,
            OsStr::new("/sentinel/home"),
            OsStr::new("/sentinel/pwd"),
        )
        .expect_err("missing command");
        assert!(
            error.starts_with("could not run holosmith-updater-absent-command: "),
            "{error}"
        );
        let written = fs::read_to_string(&log).expect("log");
        assert_eq!(written, "$ holosmith-updater-absent-command --version\n");
        let _ = fs::remove_dir_all(cwd);
    }

    #[test]
    fn logged_commands_append_output_and_fail_with_their_tail() {
        let log = temp_log("logged");
        let cwd = log.parent().expect("parent");
        run_logged(
            &log,
            "/bin/sh",
            &["-c", "printf 'build output\\n'"],
            cwd,
            OsStr::new("/sentinel/home"),
            OsStr::new("/sentinel/pwd"),
        )
        .expect("successful command");
        let written = fs::read_to_string(&log).expect("log");
        assert!(
            written.starts_with("$ /bin/sh -c printf 'build output\\n'\n"),
            "{written}"
        );
        assert!(written.contains("build output\n"), "{written}");

        let error = run_logged(
            &log,
            "/bin/sh",
            &["-c", "printf 'bad thing\\n' >&2; exit 4"],
            cwd,
            OsStr::new("/sentinel/home"),
            OsStr::new("/sentinel/pwd"),
        )
        .expect_err("failing command");
        assert_eq!(error, "bad thing");
        let written = fs::read_to_string(&log).expect("log");
        assert!(written.contains("bad thing\n"), "{written}");
        let _ = fs::remove_dir_all(cwd);
    }
}
