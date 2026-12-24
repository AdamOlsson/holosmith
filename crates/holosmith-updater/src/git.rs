//! Host-side git operations: resolve local refs, export a commit into scratch and copy the deployment `.env`.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use crate::command;
use crate::log;
use crate::paths;
use crate::report::{is_full_commit, short};
use crate::run::Settings;

fn rev_parse_verify_args(settings: &Settings, revision: String) -> [OsString; 5] {
    [
        OsString::from("-C"),
        settings.deploy_root.as_os_str().to_os_string(),
        OsString::from("rev-parse"),
        OsString::from("--verify"),
        OsString::from(revision),
    ]
}

/// Resolve `refs/heads/master` to the full commit SHA it names in the deployment checkout, never `HEAD`.
pub(crate) fn resolve_master(settings: &Settings, log_path: &Path) -> Result<String, String> {
    resolve_master_with_program(settings, log_path, "git")
}

fn resolve_master_with_program(
    settings: &Settings,
    log_path: &Path,
    program: &str,
) -> Result<String, String> {
    let args = rev_parse_verify_args(settings, format!("{}^{{commit}}", paths::MASTER_REF));
    let captured = match command::run_captured(
        log_path,
        program,
        &args,
        &settings.deploy_root,
        &settings.home,
        &settings.pwd,
    ) {
        Ok(captured) => captured,
        Err(reason) => {
            let sentence = format!(
                "local master refs/heads/master could not be resolved in {}: {reason}",
                settings.deploy_root.display()
            );
            let _ = log::append_line(log_path, &format!("{sentence}\n"));
            return Err(sentence);
        }
    };
    if !captured.status.success() {
        let reason = log::failure_reason(program, &captured.stderr, captured.status);
        let sentence = format!(
            "local master refs/heads/master could not be resolved in {}: {reason}",
            settings.deploy_root.display()
        );
        let _ = log::append_line(log_path, &format!("{sentence}\n"));
        return Err(sentence);
    }
    let output = String::from_utf8_lossy(&captured.stdout);
    let commit = output.strip_suffix('\n').unwrap_or(&output);
    let commit = commit.strip_suffix('\r').unwrap_or(commit);
    if !is_full_commit(commit) {
        let shown = if commit.trim().is_empty() {
            "nothing".to_string()
        } else {
            format!("`{}`", commit.chars().take(80).collect::<String>())
        };
        let sentence = format!(
            "local master refs/heads/master could not be resolved in {}: git returned {shown} instead of a full 40- or 64-character hexadecimal commit",
            settings.deploy_root.display()
        );
        let _ = log::append_line(log_path, &format!("{sentence}\n"));
        return Err(sentence);
    }
    Ok(commit.to_string())
}

/// Verify that the recorded previous commit still exists in local history.
pub(crate) fn verify_previous(
    settings: &Settings,
    log_path: &Path,
    commit: &str,
) -> Result<(), String> {
    verify_previous_with_program(settings, log_path, commit, "git")
}

fn verify_previous_with_program(
    settings: &Settings,
    log_path: &Path,
    commit: &str,
    program: &str,
) -> Result<(), String> {
    let args = rev_parse_verify_args(settings, format!("{commit}^{{commit}}"));
    let captured = match command::run_captured(
        log_path,
        program,
        &args,
        &settings.deploy_root,
        &settings.home,
        &settings.pwd,
    ) {
        Ok(captured) => captured,
        Err(reason) => {
            let sentence = missing_previous_sentence(commit);
            let _ = log::append_line(log_path, &format!("{sentence} ({reason})\n"));
            return Err(sentence);
        }
    };
    if captured.status.success() {
        return Ok(());
    }
    let reason = log::failure_reason(program, &captured.stderr, captured.status);
    let sentence = missing_previous_sentence(commit);
    let _ = log::append_line(log_path, &format!("{sentence} ({reason})\n"));
    Err(sentence)
}

fn missing_previous_sentence(commit: &str) -> String {
    format!(
        "the previous commit {} is missing from the local git history",
        short(commit)
    )
}

/// Export `commit` with `git archive`, extract it into a fresh scratch tree, and copy the checkout's `.env`.
pub(crate) fn export_tree(
    settings: &Settings,
    log_path: &Path,
    scratch_dir: &Path,
    label: &str,
    commit: &str,
) -> Result<PathBuf, String> {
    let tree = scratch_dir.join(label);
    fs::create_dir_all(&tree).map_err(|error| {
        format!(
            "cannot create the update scratch tree {}: {error}",
            tree.display()
        )
    })?;
    let tar_path = scratch_dir.join(format!("{label}.tar"));
    let mut output_arg = OsString::from("--output=");
    output_arg.push(tar_path.as_os_str());
    let archive_args = [
        OsString::from("-C"),
        settings.deploy_root.as_os_str().to_os_string(),
        OsString::from("archive"),
        OsString::from("--format=tar"),
        output_arg,
        OsString::from(commit),
    ];
    let captured = command::run_captured(
        log_path,
        "git",
        &archive_args,
        &settings.deploy_root,
        &settings.home,
        &settings.pwd,
    )?;
    if !captured.status.success() {
        let reason = log::failure_reason("git", &captured.stderr, captured.status);
        let sentence = format!("git archive of {} failed: {reason}", short(commit));
        let _ = log::append_line(log_path, &format!("{sentence}\n"));
        append_stderr(log_path, &captured.stderr);
        return Err(sentence);
    }
    let extract_args = [
        OsString::from("-xf"),
        tar_path.as_os_str().to_os_string(),
        OsString::from("-C"),
        tree.as_os_str().to_os_string(),
    ];
    let captured = command::run_captured(
        log_path,
        "tar",
        &extract_args,
        &tree,
        &settings.home,
        &settings.pwd,
    )?;
    if !captured.status.success() {
        let reason = log::failure_reason("tar", &captured.stderr, captured.status);
        let sentence = format!("extracting {} failed: {reason}", short(commit));
        let _ = log::append_line(log_path, &format!("{sentence}\n"));
        append_stderr(log_path, &captured.stderr);
        return Err(sentence);
    }
    if let Err(error) = fs::remove_file(&tar_path) {
        let _ = log::append_line(
            log_path,
            &format!(
                "could not remove the update archive {}: {error}\n",
                tar_path.display()
            ),
        );
    }
    let source = settings.deploy_root.join(paths::ENV_FILE);
    let target = tree.join(paths::ENV_FILE);
    if let Err(error) = fs::copy(&source, &target) {
        let sentence = format!(
            "the deployment checkout has no readable .env at {}: {error}",
            source.display()
        );
        let _ = log::append_line(log_path, &format!("{sentence}\n"));
        return Err(sentence);
    }
    Ok(tree)
}

fn append_stderr(log_path: &Path, stderr: &[u8]) {
    let text = String::from_utf8_lossy(log::tail_bytes(stderr));
    let trimmed = text.trim_end();
    if !trimmed.is_empty() {
        let _ = log::append_line(log_path, &format!("{trimmed}\n"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn temp_dir(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "hs-updater-git-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("temp dir");
        path
    }

    fn settings(root: &Path) -> Settings {
        Settings::new(
            root.to_path_buf(),
            root.join("update"),
            root.join("config.toml"),
            OsString::from("/sentinel/home"),
            OsString::from("/sentinel/pwd"),
        )
        .expect("settings")
    }

    fn executable(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("script");
        let mut permissions = fs::metadata(&path).expect("script metadata").permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&path, permissions).expect("script executable");
        path
    }

    fn output_script(dir: &Path, name: &str, output: &str) -> PathBuf {
        let data = dir.join(format!("{name}.out"));
        fs::write(&data, output).expect("script output");
        executable(
            dir,
            &format!("{name}.sh"),
            &format!("cat '{}'", data.display()),
        )
    }

    #[test]
    fn resolve_master_accepts_only_a_full_hex_commit() {
        let root = temp_dir("resolve");
        let settings = settings(&root);
        let log_path = root.join("update.log");
        let valid = "0123456789abcdef0123456789abcdef01234567";
        let sha256 = "0123456789abcdef".repeat(4);

        for (label, output, expected) in [
            ("valid", format!("{valid}\n"), valid.to_string()),
            ("valid-sha256", format!("{sha256}\n"), sha256),
            ("valid-no-newline", valid.to_string(), valid.to_string()),
        ] {
            let program = output_script(&root, label, &output);
            let resolved = resolve_master_with_program(
                &settings,
                &log_path,
                program.to_str().expect("utf8 script path"),
            );
            assert_eq!(resolved, Ok(expected), "{label}");
        }

        for (label, output) in [
            ("empty", String::new()),
            ("short", "abc1234\n".to_string()),
            ("leading-space", format!(" {valid}\n")),
            ("trailing-space", format!("{valid} \n")),
            ("two-lines", format!("{valid}\n{valid}\n")),
            ("non-hex", format!("{}g\n", &valid[..39])),
        ] {
            let program = output_script(&root, label, &output);
            let resolved = resolve_master_with_program(
                &settings,
                &log_path,
                program.to_str().expect("utf8 script path"),
            );
            let error = resolved.expect_err(label);
            assert!(
                error.contains("refs/heads/master could not be resolved"),
                "{label}: {error}"
            );
            assert!(
                error.contains("instead of a full 40- or 64-character hexadecimal commit"),
                "{label}: {error}"
            );
        }

        let log = fs::read_to_string(&log_path).expect("log");
        assert!(log.contains("refs/heads/master"), "{log}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn verify_previous_spawn_and_command_failures_use_the_contracted_sentence() {
        let root = temp_dir("verify");
        let settings = settings(&root);
        let log_path = root.join("update.log");
        let commit = "0123456789abcdef0123456789abcdef01234567";
        let expected = format!(
            "the previous commit {} is missing from the local git history",
            &commit[..7]
        );

        let error = verify_previous_with_program(
            &settings,
            &log_path,
            commit,
            "holosmith-updater-absent-git",
        )
        .expect_err("spawn failure");
        assert_eq!(error, expected);
        let log = fs::read_to_string(&log_path).expect("log");
        assert!(
            log.contains("could not run holosmith-updater-absent-git"),
            "{log}"
        );

        let failing = executable(
            &root,
            "failing-git",
            "echo 'fatal: Needed a single revision' >&2\nexit 128",
        );
        let error = verify_previous_with_program(
            &settings,
            &log_path,
            commit,
            failing.to_str().expect("utf8 script path"),
        )
        .expect_err("command failure");
        assert_eq!(error, expected);
        let log = fs::read_to_string(&log_path).expect("log");
        assert!(log.contains("fatal: Needed a single revision"), "{log}");

        let succeeding = executable(&root, "ok-git", "exit 0");
        verify_previous_with_program(
            &settings,
            &log_path,
            commit,
            succeeding.to_str().expect("utf8 script path"),
        )
        .expect("successful verification");
        let _ = fs::remove_dir_all(&root);
    }
}
