//! Bounded command output in `update.log` and the failure-reason rules.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;

use crate::paths::{self, REASON_MAX_CHARS, TAIL_BYTES};

/// Create or truncate `update.log` at the start of every run.
pub(crate) fn truncate(update_dir: &Path) -> Result<PathBuf, String> {
    let path = paths::log_path(update_dir);
    OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&path)
        .map_err(|error| {
            format!(
                "cannot truncate the update log at {}: {error}",
                path.display()
            )
        })?;
    Ok(path)
}

/// Append text to `update.log`, creating it when absent.
pub(crate) fn append_line(path: &Path, text: &str) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|error| {
            format!(
                "cannot append to the update log at {}: {error}",
                path.display()
            )
        })?;
    file.write_all(text.as_bytes()).map_err(|error| {
        format!(
            "cannot append to the update log at {}: {error}",
            path.display()
        )
    })
}

/// The header every command gets before it is spawned.
pub(crate) fn header<S: AsRef<std::ffi::OsStr>>(program: &str, args: &[S]) -> String {
    let mut line = format!("$ {program}");
    for argument in args {
        line.push(' ');
        line.push_str(&argument.as_ref().to_string_lossy());
    }
    line.push('\n');
    line
}

/// The last [`TAIL_BYTES`] of a byte buffer.
pub(crate) fn tail_bytes(bytes: &[u8]) -> &[u8] {
    if bytes.len() > TAIL_BYTES {
        &bytes[bytes.len() - TAIL_BYTES..]
    } else {
        bytes
    }
}

/// Read at most the last [`TAIL_BYTES`] of the log bytes written since `start`.
pub(crate) fn read_log_tail(path: &Path, start: u64) -> Vec<u8> {
    let Ok(metadata) = fs::metadata(path) else {
        return Vec::new();
    };
    let end = metadata.len();
    if end <= start {
        return Vec::new();
    }
    let from = start.max(end.saturating_sub(TAIL_BYTES as u64));
    let Ok(mut file) = File::open(path) else {
        return Vec::new();
    };
    if file.seek(SeekFrom::Start(from)).is_err() {
        return Vec::new();
    }
    let mut buffer = Vec::new();
    let _ = (&mut file)
        .take(end.saturating_sub(from))
        .read_to_end(&mut buffer);
    buffer
}

/// Derive one plain failure line from a command's captured bytes and status.
pub(crate) fn failure_reason(program: &str, bytes: &[u8], status: ExitStatus) -> String {
    let tail = tail_bytes(bytes);
    let text = String::from_utf8_lossy(tail);
    if let Some(line) = text.lines().rev().find(|line| !line.trim().is_empty()) {
        let normalized = normalize(line);
        if !normalized.is_empty() {
            return normalized;
        }
    }
    status_reason(program, status)
}

fn normalize(line: &str) -> String {
    let cleaned: String = line
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    let joined = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.chars().take(REASON_MAX_CHARS).collect()
}

/// The reason when a command produced no output to name it.
pub(crate) fn status_reason(program: &str, status: ExitStatus) -> String {
    if let Some(code) = status.code() {
        format!("{program} exited with status {code}")
    } else if let Some(signal) = status.signal() {
        format!("{program} terminated by signal {signal}")
    } else {
        format!("{program} exited with an unknown status")
    }
}

/// The reason when the command could not be spawned at all.
pub(crate) fn spawn_reason(program: &str, error: &std::io::Error) -> String {
    format!("could not run {program}: {error}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn tail_bytes_keeps_only_the_last_window() {
        let oversized: Vec<u8> = (0..(TAIL_BYTES + 1234))
            .map(|index| (index % 251) as u8)
            .collect();
        let tail = tail_bytes(&oversized);
        assert_eq!(tail.len(), TAIL_BYTES);
        assert_eq!(tail, &oversized[oversized.len() - TAIL_BYTES..]);
        let short = b"short";
        assert_eq!(tail_bytes(short), short);
    }

    #[test]
    fn failure_reason_uses_the_last_non_empty_normalized_line() {
        let status = Command::new("sh")
            .args(["-c", "exit 7"])
            .status()
            .expect("sh runs");
        assert_eq!(
            failure_reason("docker", b"first line\n\n  last \t line \n  \n", status),
            "last line"
        );
        assert_eq!(
            failure_reason("docker", b"", status),
            "docker exited with status 7"
        );
        assert_eq!(
            failure_reason("docker", b"   \n\t\n", status),
            "docker exited with status 7"
        );
    }

    #[test]
    fn failure_reason_keeps_only_the_tail_of_oversized_output() {
        let status = Command::new("sh")
            .args(["-c", "exit 9"])
            .status()
            .expect("sh runs");
        let mut bytes = b"ancient-failure-line\n".to_vec();
        bytes.extend(std::iter::repeat_n(b'x', TAIL_BYTES + 64));
        bytes.extend_from_slice(b"\nrecent-failure\n");
        let reason = failure_reason("docker", &bytes, status);
        assert_eq!(reason, "recent-failure");

        let mut only_old = b"ancient-failure-line\n".to_vec();
        only_old.extend(std::iter::repeat_n(b'x', TAIL_BYTES));
        let reason = failure_reason("docker", &only_old, status);
        assert!(!reason.contains("ancient-failure-line"), "{reason}");
        assert_eq!(reason, "x".repeat(REASON_MAX_CHARS));
    }

    #[test]
    fn failure_reason_truncates_long_lines_to_300_chars() {
        let status = Command::new("sh")
            .args(["-c", "exit 1"])
            .status()
            .expect("sh runs");
        let line = "y".repeat(500);
        let reason = failure_reason("docker", line.as_bytes(), status);
        assert_eq!(reason.chars().count(), REASON_MAX_CHARS);
        assert_eq!(reason, "y".repeat(REASON_MAX_CHARS));
    }

    #[test]
    fn control_characters_collapse_to_one_space() {
        let status = Command::new("sh")
            .args(["-c", "exit 1"])
            .status()
            .expect("sh runs");
        assert_eq!(
            failure_reason("docker", b"error:\x1b[31mboom\x1b[0m\r\n", status),
            "error: [31mboom [0m"
        );
    }

    #[test]
    fn status_reasons_cover_exit_codes_and_signals() {
        let exited = Command::new("sh")
            .args(["-c", "exit 3"])
            .status()
            .expect("sh runs");
        assert_eq!(
            status_reason("docker", exited),
            "docker exited with status 3"
        );
        let signaled = ExitStatus::from_raw(9);
        assert_eq!(
            status_reason("docker", signaled),
            "docker terminated by signal 9"
        );
    }

    #[test]
    fn headers_name_the_program_and_arguments() {
        assert_eq!(
            header("docker", &["compose", "up", "-d"]),
            "$ docker compose up -d\n"
        );
        assert_eq!(
            header(
                "git",
                &[
                    std::ffi::OsString::from("-C"),
                    std::ffi::OsString::from("/deploy"),
                    std::ffi::OsString::from("archive")
                ]
            ),
            "$ git -C /deploy archive\n"
        );
    }

    #[test]
    fn read_log_tail_reads_only_bytes_after_start_within_the_tail_window() {
        let dir = std::env::temp_dir().join(format!(
            "hs-updater-log-tail-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("update.log");

        assert!(
            read_log_tail(&path, 0).is_empty(),
            "a missing log has no tail"
        );

        fs::write(&path, b"header\nfirst\n").expect("initial log");
        let start = fs::metadata(&path).expect("metadata").len();
        assert!(
            read_log_tail(&path, start).is_empty(),
            "nothing was appended after start"
        );
        assert!(
            read_log_tail(&path, u64::MAX).is_empty(),
            "start past the end reads nothing"
        );

        let mut appended = b"second\n".to_vec();
        appended.extend(std::iter::repeat_n(b'z', TAIL_BYTES));
        appended.extend_from_slice(b"last\n");
        OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("open log")
            .write_all(&appended)
            .expect("append log");
        let tail = read_log_tail(&path, start);
        assert_eq!(tail.len(), TAIL_BYTES);
        assert!(
            tail.ends_with(b"last\n"),
            "tail must end with the last bytes"
        );
        assert!(
            !tail
                .windows(b"second".len())
                .any(|window| window == b"second"),
            "bytes older than the tail window are excluded"
        );
        assert_eq!(tail, &appended[appended.len() - TAIL_BYTES..]);

        let small = dir.join("small.log");
        fs::write(&small, b"prefix").expect("small log");
        let start = fs::metadata(&small).expect("metadata").len();
        OpenOptions::new()
            .append(true)
            .open(&small)
            .expect("open small log")
            .write_all(b"tail")
            .expect("append small log");
        assert_eq!(read_log_tail(&small, start), b"tail");
        assert_eq!(read_log_tail(&small, 0), b"prefixtail");

        let _ = fs::remove_dir_all(&dir);
    }
}
