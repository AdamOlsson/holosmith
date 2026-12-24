//! Integration tests for the updater binary: real git/tar, a temp deployment repo, and a stand-in `docker` on PATH.

mod support;

use std::fs;

use holosmith_updater::Status;
use support::{
    FakeDocker, TempTree, assert_sentinel_environment, read_deployment, read_log, read_report,
    write_deployment,
};

const PREVIOUS_REPO_MARKER: &str = "previous-marker";
const NEW_REPO_MARKER: &str = "new-marker";

fn master_repo(label: &str, marker: &str) -> (TempTree, String) {
    let tree = TempTree::new(label);
    tree.write("marker.txt", &format!("{marker}\n"));
    tree.write("state.txt", "master-state\n");
    let commit = tree.commit_all("master");
    tree.write_env("HOLOSMITH_UID=1000\nHOLOSMITH_GID=1000\n");
    (tree, commit)
}

fn repo_with_previous_and_new(label: &str) -> (TempTree, String, String) {
    let tree = TempTree::new(label);
    tree.write("marker.txt", &format!("{PREVIOUS_REPO_MARKER}\n"));
    tree.write("state.txt", "previous-state\n");
    let previous = tree.commit_all("previous");
    tree.write("marker.txt", &format!("{NEW_REPO_MARKER}\n"));
    tree.write("state.txt", "new-state\n");
    let new = tree.commit_all("new");
    tree.write_env("HOLOSMITH_UID=42\nHOLOSMITH_GID=42\n");
    (tree, previous, new)
}

fn stderr_of(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

#[test]
fn cli_refusals_exit_two_without_touching_state_or_docker() {
    let fake = FakeDocker::new("cli");
    let update_dir = fake.update_dir();
    let repo = TempTree::new("cli-repo");
    let repo_path = repo.path().to_str().expect("utf8 repo path");
    let cases: Vec<Vec<&str>> = vec![
        vec![],
        vec!["--deploy-root", repo_path],
        vec!["--apply", "--unknown"],
        vec!["--apply", "--deploy-root"],
        vec!["--apply", "--update-dir"],
        vec!["--apply", "--config"],
        vec!["--apply", "--deploy-root", "one", "--deploy-root", "two"],
        vec!["--apply", "--update-dir", "one", "--update-dir", "two"],
        vec!["--apply", "--config", "one", "--config", "two"],
        vec!["--apply", "positional"],
    ];
    for args in cases {
        let output = fake.command().args(&args).output().expect("updater runs");
        assert_eq!(
            output.status.code(),
            Some(2),
            "args={args:?} stderr={}",
            stderr_of(&output)
        );
        let stderr = stderr_of(&output);
        assert!(
            stderr.contains("usage: holosmith-updater --apply"),
            "usage missing for {args:?}: {stderr}"
        );
        assert!(
            !update_dir.join("report.json").exists(),
            "refusal wrote report for {args:?}"
        );
        assert!(
            !update_dir.join("update.log").exists(),
            "refusal wrote log for {args:?}"
        );
    }
    assert!(
        !update_dir.exists(),
        "refusals must not create the update dir"
    );
    assert!(fake.calls().is_empty(), "refusals must not call docker");
}

#[test]
fn missing_home_or_pwd_is_an_invocation_error_naming_the_variable() {
    let fake = FakeDocker::new("missing-env");
    let (tree, _) = master_repo("missing-env-repo", "m");
    let update_dir = fake.update_dir();
    for variable in ["HOME", "PWD"] {
        let output = fake
            .command()
            .env_remove(variable)
            .arg("--apply")
            .arg("--deploy-root")
            .arg(tree.path())
            .arg("--update-dir")
            .arg(&update_dir)
            .arg("--config")
            .arg(fake.config_path())
            .output()
            .expect("updater runs");
        assert_eq!(output.status.code(), Some(1), "{variable}");
        assert!(
            stderr_of(&output).contains(variable),
            "{variable} was not named: {}",
            stderr_of(&output)
        );
        assert!(
            !update_dir.exists(),
            "{variable} must fail before apply starts"
        );
    }
    assert!(fake.calls().is_empty());
}

#[test]
fn success_archives_local_master_ignoring_checkout_dirty_state() {
    let fake = FakeDocker::new("success");
    let tree = TempTree::new("success-repo");
    tree.write("marker.txt", "master-A\n");
    tree.write("state.txt", "alpha\n");
    let master = tree.commit_all("master A");
    tree.branch("other");
    tree.write("marker.txt", "other-B\n");
    tree.write("other.txt", "other-only\n");
    tree.commit_all("other B");
    tree.write("state.txt", "dirty working tree\n");
    tree.write("untracked.txt", "untracked\n");
    tree.write("dirty.txt", "dirty-only\n");
    tree.write_env("HOLOSMITH_UID=1234\nHOLOSMITH_GID=5678\n");
    let update_dir = fake.update_dir();

    let output = fake.run_update(tree.path(), &update_dir);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr={}",
        stderr_of(&output)
    );

    let report = read_report(&update_dir);
    assert_eq!(report.status, Status::Succeeded);
    assert_eq!(report.commit.as_deref(), Some(master.as_str()));
    assert_eq!(report.previous_commit, None);
    assert_eq!(report.message, format!("updated to {}", &master[..7]));
    let finished = report.finished_at.expect("finished_at is set");
    assert!(report.started_at <= finished);
    assert_eq!(read_deployment(&update_dir).commit, master);

    let calls = fake.calls();
    let expected = [
        "[compose][--profile][updater][build][updater]",
        "[inspect][--format][{{.Id}}][controller]",
        "[compose][up][-d][--build][--wait][--wait-timeout][120]",
        "[inspect][--format][{{.Id}}][controller]",
        "[inspect][--format][{{.State.Health.Status}}][controller]",
        "[inspect][--format][{{.State.Health.Status}}][broker]",
    ];
    assert_eq!(calls.len(), expected.len(), "calls={calls:#?}");
    for (call, fragment) in calls.iter().zip(expected) {
        assert!(call.contains(fragment), "call {call} missing {fragment}");
    }
    assert_sentinel_environment(&calls, &update_dir);
    assert!(!update_dir.join("scratch").exists());

    let log = read_log(&update_dir);
    assert!(log.contains("updater image built"), "{log}");
    assert!(log.contains("compose up completed"), "{log}");

    let captures = fake.captures();
    let first = captures.lines().next().expect("a captured tree");
    assert!(first.contains("marker.txt=master-A;"), "{first}");
    assert!(first.contains("state.txt=alpha;"), "{first}");
    assert!(
        first.contains(".env=HOLOSMITH_UID=1234;HOLOSMITH_GID=5678;"),
        "{first}"
    );
    assert!(first.contains("other.txt=<absent>"), "{first}");
    assert!(first.contains("dirty.txt=<absent>"), "{first}");
    assert!(first.contains("untracked.txt=<absent>"), "{first}");
}

#[test]
fn already_current_short_circuits_without_docker() {
    let fake = FakeDocker::new("current");
    let (tree, master) = master_repo("current-repo", "m");
    let update_dir = fake.update_dir();
    write_deployment(&update_dir, &master);
    let deployment_before =
        fs::read_to_string(update_dir.join("deployment.json")).expect("deployment before");
    fs::write(update_dir.join("update.log"), "stale log line\n").expect("stale log");

    let output = fake.run_update(tree.path(), &update_dir);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr={}",
        stderr_of(&output)
    );

    assert!(
        fake.calls().is_empty(),
        "already-current must not call docker"
    );
    let report = read_report(&update_dir);
    assert_eq!(report.status, Status::Succeeded);
    assert_eq!(report.commit.as_deref(), Some(master.as_str()));
    assert_eq!(report.previous_commit.as_deref(), Some(master.as_str()));
    assert_eq!(report.message, format!("already at {}", &master[..7]));
    assert!(report.finished_at.is_some());
    assert_eq!(
        fs::read_to_string(update_dir.join("deployment.json")).expect("deployment after"),
        deployment_before
    );
    let log = read_log(&update_dir);
    assert!(!log.contains("stale log line"), "{log}");
    assert!(
        log.contains(&format!("already at {}", &master[..7])),
        "{log}"
    );
    assert!(!update_dir.join("scratch").exists());
}

#[test]
fn missing_local_master_fails_without_docker() {
    let fake = FakeDocker::new("no-master");
    let tree = TempTree::new("no-master-repo");
    tree.write("marker.txt", "other\n");
    tree.commit_all("other");
    tree.rename_branch("master", "other-branch");
    tree.write_env("HOLOSMITH_UID=1000\n");
    let update_dir = fake.update_dir();

    let output = fake.run_update(tree.path(), &update_dir);
    assert_eq!(
        output.status.code(),
        Some(1),
        "stderr={}",
        stderr_of(&output)
    );
    let report = read_report(&update_dir);
    assert_eq!(report.status, Status::Failed);
    assert_eq!(report.commit, None);
    assert_eq!(report.previous_commit, None);
    assert!(
        report.message.contains("refs/heads/master"),
        "{}",
        report.message
    );
    assert!(report.finished_at.is_some());
    assert!(fake.calls().is_empty());
    assert!(!update_dir.join("deployment.json").exists());
    assert!(!update_dir.join("scratch").exists());
    let log = read_log(&update_dir);
    assert!(log.contains("rev-parse"), "{log}");
}

#[test]
fn updater_image_build_failure_reports_failed_without_rollback() {
    let fake = FakeDocker::new("build-fail");
    let (tree, previous, new_master) = repo_with_previous_and_new("build-fail-repo");
    let update_dir = fake.update_dir();
    write_deployment(&update_dir, &previous);
    let deployment_before =
        fs::read_to_string(update_dir.join("deployment.json")).expect("deployment before");
    fake.mark("fail_updater_build");

    let output = fake.run_update(tree.path(), &update_dir);
    assert_eq!(
        output.status.code(),
        Some(1),
        "stderr={}",
        stderr_of(&output)
    );
    let report = read_report(&update_dir);
    assert_eq!(report.status, Status::Failed);
    assert_eq!(report.commit.as_deref(), Some(new_master.as_str()));
    assert_eq!(report.previous_commit.as_deref(), Some(previous.as_str()));
    assert_eq!(
        report.message,
        format!(
            "update to {} failed: updater image build failed",
            &new_master[..7]
        )
    );
    assert_eq!(
        fs::read_to_string(update_dir.join("deployment.json")).expect("deployment after"),
        deployment_before
    );

    let calls = fake.calls();
    assert_eq!(calls.len(), 2, "calls={calls:#?}");
    assert!(calls[0].contains("[compose][--profile][updater][build][updater]"));
    assert!(calls[1].contains("[compose][logs][--no-color][--tail][200][controller][broker]"));
    assert!(!calls.iter().any(|call| call.contains("[compose][up]")));
    let log = read_log(&update_dir);
    assert!(log.contains("updater image build failed"), "{log}");
    assert!(log.contains("controller-log-line"), "{log}");
    assert!(log.contains("broker-log-line"), "{log}");
    assert!(!update_dir.join("scratch").exists());
}

#[test]
fn up_failure_rolls_back_to_the_previous_commit() {
    let fake = FakeDocker::new("rollback");
    let (tree, previous, new_master) = repo_with_previous_and_new("rollback-repo");
    let update_dir = fake.update_dir();
    write_deployment(&update_dir, &previous);
    let deployment_before =
        fs::read_to_string(update_dir.join("deployment.json")).expect("deployment before");
    fake.mark("fail_up");

    let output = fake.run_update(tree.path(), &update_dir);
    assert_eq!(
        output.status.code(),
        Some(1),
        "stderr={}",
        stderr_of(&output)
    );
    let report = read_report(&update_dir);
    assert_eq!(report.status, Status::RolledBack);
    assert_eq!(report.commit.as_deref(), Some(new_master.as_str()));
    assert_eq!(report.previous_commit.as_deref(), Some(previous.as_str()));
    assert_eq!(
        report.message,
        format!(
            "update to {} failed: new stack up failed; rolled back to {}",
            &new_master[..7],
            &previous[..7]
        )
    );
    assert_eq!(
        fs::read_to_string(update_dir.join("deployment.json")).expect("deployment after"),
        deployment_before
    );

    let calls = fake.calls();
    let expected = [
        "[compose][--profile][updater][build][updater]",
        "[inspect][--format][{{.Id}}][controller]",
        "[compose][up][-d][--build][--wait][--wait-timeout][120]",
        "[compose][logs][--no-color][--tail][200][controller][broker]",
        "[compose][--profile][updater][build][updater]",
        "[compose][up][-d][--build][--wait][--wait-timeout][120]",
        "[inspect][--format][{{.State.Health.Status}}][controller]",
        "[inspect][--format][{{.State.Health.Status}}][broker]",
    ];
    assert_eq!(calls.len(), expected.len(), "calls={calls:#?}");
    for (call, fragment) in calls.iter().zip(expected) {
        assert!(call.contains(fragment), "call {call} missing {fragment}");
    }
    assert_sentinel_environment(&calls, &update_dir);
    assert!(!update_dir.join("scratch").exists());

    let log = read_log(&update_dir);
    assert!(log.contains("new stack up failed"), "{log}");
    assert!(log.contains("controller-log-line"), "{log}");
    assert!(log.contains("broker-log-line"), "{log}");
    assert!(log.contains("updater image built"), "{log}");
    assert!(log.contains("compose up completed"), "{log}");

    let captures = fake.captures();
    assert!(
        captures
            .lines()
            .any(|line| line.contains("marker.txt=new-marker;")
                && line.contains("state.txt=new-state;")),
        "{captures}"
    );
    assert!(
        captures
            .lines()
            .any(|line| line.contains("marker.txt=previous-marker;")
                && line.contains("state.txt=previous-state;")
                && line.contains(".env=HOLOSMITH_UID=42;")),
        "{captures}"
    );
}

#[test]
fn first_update_failure_has_no_previous_state_to_roll_back_to() {
    let fake = FakeDocker::new("first-fail");
    let (tree, master) = master_repo("first-fail-repo", NEW_REPO_MARKER);
    let update_dir = fake.update_dir();
    fake.mark("fail_up");

    let output = fake.run_update(tree.path(), &update_dir);
    assert_eq!(
        output.status.code(),
        Some(1),
        "stderr={}",
        stderr_of(&output)
    );
    let report = read_report(&update_dir);
    assert_eq!(report.status, Status::Failed);
    assert_eq!(report.commit.as_deref(), Some(master.as_str()));
    assert_eq!(report.previous_commit, None);
    assert_eq!(
        report.message,
        format!(
            "update to {} failed: new stack up failed; there is no previous deployment state to roll back to",
            &master[..7]
        )
    );
    assert!(!update_dir.join("deployment.json").exists());

    let calls = fake.calls();
    let expected = [
        "[compose][--profile][updater][build][updater]",
        "[inspect][--format][{{.Id}}][controller]",
        "[compose][up][-d][--build][--wait][--wait-timeout][120]",
        "[compose][logs][--no-color][--tail][200][controller][broker]",
    ];
    assert_eq!(calls.len(), expected.len(), "calls={calls:#?}");
    for (call, fragment) in calls.iter().zip(expected) {
        assert!(call.contains(fragment), "call {call} missing {fragment}");
    }
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.contains("[compose][up]"))
            .count(),
        1
    );
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.contains("[compose][--profile][updater][build]"))
            .count(),
        1
    );
    assert!(!update_dir.join("scratch").exists());
}

#[test]
fn rollback_failure_names_both_errors_and_keeps_deployment_state() {
    let fake = FakeDocker::new("rollback-fail-up");
    let (tree, previous, new_master) = repo_with_previous_and_new("rollback-fail-up-repo");
    let update_dir = fake.update_dir();
    write_deployment(&update_dir, &previous);
    let deployment_before =
        fs::read_to_string(update_dir.join("deployment.json")).expect("deployment before");
    fake.mark("fail_up");
    fake.mark("fail_rollback_up");

    let output = fake.run_update(tree.path(), &update_dir);
    assert_eq!(
        output.status.code(),
        Some(1),
        "stderr={}",
        stderr_of(&output)
    );
    let report = read_report(&update_dir);
    assert_eq!(report.status, Status::Failed);
    assert_eq!(
        report.message,
        format!(
            "update to {} failed: new stack up failed; rollback to {} failed: rollback stack up failed",
            &new_master[..7],
            &previous[..7]
        )
    );
    assert_eq!(report.commit.as_deref(), Some(new_master.as_str()));
    assert_eq!(report.previous_commit.as_deref(), Some(previous.as_str()));
    assert_eq!(
        fs::read_to_string(update_dir.join("deployment.json")).expect("deployment after"),
        deployment_before
    );
    let calls = fake.calls();
    let expected = [
        "[compose][--profile][updater][build][updater]",
        "[inspect][--format][{{.Id}}][controller]",
        "[compose][up][-d][--build][--wait][--wait-timeout][120]",
        "[compose][logs][--no-color][--tail][200][controller][broker]",
        "[compose][--profile][updater][build][updater]",
        "[compose][up][-d][--build][--wait][--wait-timeout][120]",
        "[compose][logs][--no-color][--tail][200][controller][broker]",
    ];
    assert_eq!(calls.len(), expected.len(), "calls={calls:#?}");
    for (call, fragment) in calls.iter().zip(expected) {
        assert!(call.contains(fragment), "call {call} missing {fragment}");
    }
    assert!(
        !calls
            .iter()
            .any(|call| call.contains("{{.State.Health.Status}}"))
    );
    assert!(!update_dir.join("scratch").exists());
}

#[test]
fn rollback_build_failure_names_both_errors() {
    let fake = FakeDocker::new("rollback-fail-build");
    let (tree, previous, new_master) = repo_with_previous_and_new("rollback-fail-build-repo");
    let update_dir = fake.update_dir();
    write_deployment(&update_dir, &previous);
    fake.mark("fail_up");
    fake.mark("fail_rollback_build");

    let output = fake.run_update(tree.path(), &update_dir);
    assert_eq!(
        output.status.code(),
        Some(1),
        "stderr={}",
        stderr_of(&output)
    );
    let report = read_report(&update_dir);
    assert_eq!(report.status, Status::Failed);
    assert_eq!(
        report.message,
        format!(
            "update to {} failed: new stack up failed; rollback to {} failed: rollback image build failed",
            &new_master[..7],
            &previous[..7]
        )
    );
    assert_eq!(read_deployment(&update_dir).commit, previous);
    let calls = fake.calls();
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.contains("[compose][up]"))
            .count(),
        1,
        "rollback must not run compose up after its build fails: {calls:#?}"
    );
    assert!(!update_dir.join("scratch").exists());
}

#[test]
fn previous_commit_missing_from_local_history_refuses_rollback() {
    let fake = FakeDocker::new("missing-previous");
    let (tree, master) = master_repo("missing-previous-repo", NEW_REPO_MARKER);
    let update_dir = fake.update_dir();
    let missing_previous = "0123456789abcdef0123456789abcdef01234567";
    write_deployment(&update_dir, missing_previous);
    let deployment_before =
        fs::read_to_string(update_dir.join("deployment.json")).expect("deployment before");
    fake.mark("fail_up");

    let output = fake.run_update(tree.path(), &update_dir);
    assert_eq!(
        output.status.code(),
        Some(1),
        "stderr={}",
        stderr_of(&output)
    );
    let report = read_report(&update_dir);
    assert_eq!(report.status, Status::Failed);
    assert_eq!(report.commit.as_deref(), Some(master.as_str()));
    assert_eq!(report.previous_commit.as_deref(), Some(missing_previous));
    assert_eq!(
        report.message,
        format!(
            "update to {} failed: new stack up failed; rollback to {} failed: the previous commit {} is missing from the local git history",
            &master[..7],
            &missing_previous[..7],
            &missing_previous[..7]
        )
    );
    assert_eq!(
        fs::read_to_string(update_dir.join("deployment.json")).expect("deployment after"),
        deployment_before
    );
    let calls = fake.calls();
    assert_eq!(calls.len(), 4, "calls={calls:#?}");
    assert!(
        !calls
            .iter()
            .skip(3)
            .any(|call| call.contains("[compose][up]") || call.contains("[compose][--profile]"))
    );
    assert!(!update_dir.join("scratch").exists());
}

#[test]
fn same_controller_id_is_a_stack_failure_and_with_previous_rolls_back() {
    let fake = FakeDocker::new("same-id-first");
    let (tree, master) = master_repo("same-id-first-repo", NEW_REPO_MARKER);
    let update_dir = fake.update_dir();
    fake.mark("same_controller_id");
    let output = fake.run_update(tree.path(), &update_dir);
    assert_eq!(
        output.status.code(),
        Some(1),
        "stderr={}",
        stderr_of(&output)
    );
    let report = read_report(&update_dir);
    assert_eq!(report.status, Status::Failed);
    assert!(
        report.message.contains("was not replaced"),
        "{}",
        report.message
    );
    assert!(
        report
            .message
            .contains("there is no previous deployment state"),
        "{}",
        report.message
    );
    assert_eq!(report.commit.as_deref(), Some(master.as_str()));
    assert!(!update_dir.join("deployment.json").exists());
    assert!(
        !fake
            .calls()
            .iter()
            .any(|call| call.contains("{{.State.Health.Status}}"))
    );

    let fake = FakeDocker::new("same-id-rollback");
    let (tree, previous, new_master) = repo_with_previous_and_new("same-id-rollback-repo");
    let update_dir = fake.update_dir();
    write_deployment(&update_dir, &previous);
    fake.mark("same_controller_id");
    let output = fake.run_update(tree.path(), &update_dir);
    assert_eq!(
        output.status.code(),
        Some(1),
        "stderr={}",
        stderr_of(&output)
    );
    let report = read_report(&update_dir);
    assert_eq!(report.status, Status::RolledBack);
    assert!(
        report.message.contains("was not replaced"),
        "{}",
        report.message
    );
    assert_eq!(
        report.message,
        format!(
            "update to {} failed: the controller container was not replaced (id old-controller-id is unchanged); rolled back to {}",
            &new_master[..7],
            &previous[..7]
        )
    );
    assert_eq!(read_deployment(&update_dir).commit, previous);
    assert_eq!(
        fake.calls()
            .iter()
            .filter(|call| call.contains("[compose][up]"))
            .count(),
        2
    );
    assert!(!update_dir.join("scratch").exists());
}

#[test]
fn unhealthy_or_missing_health_or_id_is_rejected_even_when_up_exits_zero() {
    for (label, marker, expected_fragment) in [
        (
            "unhealthy-controller",
            "unhealthy_controller",
            "controller health check failed",
        ),
        (
            "unhealthy-broker",
            "unhealthy_broker",
            "broker health check failed",
        ),
        (
            "health-missing",
            "health_missing",
            "controller health check failed",
        ),
        (
            "missing-id",
            "missing_controller_id",
            "could not read the new controller container id",
        ),
    ] {
        let fake = FakeDocker::new(label);
        let (tree, master) = master_repo(&format!("{label}-repo"), NEW_REPO_MARKER);
        let update_dir = fake.update_dir();
        fake.mark(marker);
        let output = fake.run_update(tree.path(), &update_dir);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{label}: stderr={}",
            stderr_of(&output)
        );
        let report = read_report(&update_dir);
        assert_eq!(report.status, Status::Failed, "{label}");
        assert_eq!(report.commit.as_deref(), Some(master.as_str()), "{label}");
        assert!(
            report.message.contains(expected_fragment),
            "{label}: {}",
            report.message
        );
        assert!(
            report
                .message
                .contains("there is no previous deployment state"),
            "{label}: {}",
            report.message
        );
        assert!(!update_dir.join("deployment.json").exists(), "{label}");
        assert!(!update_dir.join("scratch").exists(), "{label}");
        let calls = fake.calls();
        assert_eq!(
            calls
                .iter()
                .filter(|call| call.contains("[compose][up]"))
                .count(),
            1,
            "{label}: {calls:#?}"
        );
        assert!(
            calls
                .iter()
                .any(|call| call.contains("[compose][logs][--no-color]")),
            "{label}: failure log tail was not requested: {calls:#?}"
        );
    }
}

#[test]
fn malformed_deployment_state_fails_before_building_anything() {
    let fake = FakeDocker::new("malformed");
    let (tree, master) = master_repo("malformed-repo", NEW_REPO_MARKER);
    let update_dir = fake.update_dir();
    fs::create_dir_all(&update_dir).expect("update dir");
    fs::write(update_dir.join("deployment.json"), "{broken").expect("corrupt deployment state");

    let output = fake.run_update(tree.path(), &update_dir);
    assert_eq!(
        output.status.code(),
        Some(1),
        "stderr={}",
        stderr_of(&output)
    );
    let report = read_report(&update_dir);
    assert_eq!(report.status, Status::Failed);
    assert_eq!(report.commit.as_deref(), Some(master.as_str()));
    assert_eq!(report.previous_commit, None);
    assert!(
        report.message.contains("deployment.json"),
        "{}",
        report.message
    );
    assert_eq!(
        fs::read_to_string(update_dir.join("deployment.json")).expect("deployment kept"),
        "{broken"
    );
    assert!(fake.calls().is_empty());
    assert!(!update_dir.join("scratch").exists());
}

#[test]
fn relative_deploy_root_and_update_dir_are_resolved_to_absolute_paths() {
    let fake = FakeDocker::new("relative-paths");
    let update_dir = fake.update_dir();
    let root = update_dir.parent().expect("fake root").to_path_buf();
    let tree = TempTree::new_at(root.join("repo"));
    tree.write("marker.txt", "relative-marker\n");
    let master = tree.commit_all("relative master");
    tree.write_env("HOLOSMITH_UID=7\nHOLOSMITH_GID=8\n");

    let output = fake
        .command()
        .current_dir(&root)
        .arg("--apply")
        .arg("--deploy-root")
        .arg("repo")
        .arg("--update-dir")
        .arg("update")
        .arg("--config")
        .arg(fake.config_path())
        .output()
        .expect("updater runs");
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr={}",
        stderr_of(&output)
    );
    let report = read_report(&update_dir);
    assert_eq!(report.status, Status::Succeeded);
    assert_eq!(report.commit.as_deref(), Some(master.as_str()));
    assert_eq!(read_deployment(&update_dir).commit, master);

    let calls = fake.calls();
    assert_eq!(calls.len(), 6, "calls={calls:#?}");
    assert_sentinel_environment(&calls, &update_dir);
    let captures = fake.captures();
    let first = captures.lines().next().expect("a captured tree");
    assert!(first.contains("marker.txt=relative-marker;"), "{first}");
    assert!(
        first.contains(".env=HOLOSMITH_UID=7;HOLOSMITH_GID=8;"),
        "{first}"
    );
    assert!(!update_dir.join("scratch").exists());
}

#[test]
fn missing_or_unreadable_env_fails_before_docker_and_without_rollback() {
    for (label, unreadable) in [("missing-env", false), ("unreadable-env", true)] {
        let fake = FakeDocker::new(label);
        let (tree, previous, new_master) = repo_with_previous_and_new(&format!("{label}-repo"));
        let update_dir = fake.update_dir();
        write_deployment(&update_dir, &previous);
        let deployment_before =
            fs::read_to_string(update_dir.join("deployment.json")).expect("deployment before");
        let env_path = tree.path().join(".env");
        fs::remove_file(&env_path).expect("remove env file");
        if unreadable {
            fs::create_dir(&env_path).expect("env directory");
        }

        let output = fake.run_update(tree.path(), &update_dir);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{label}: stderr={}",
            stderr_of(&output)
        );
        let report = read_report(&update_dir);
        assert_eq!(report.status, Status::Failed, "{label}");
        assert_eq!(
            report.commit.as_deref(),
            Some(new_master.as_str()),
            "{label}"
        );
        assert_eq!(
            report.previous_commit.as_deref(),
            Some(previous.as_str()),
            "{label}"
        );
        assert!(
            report.message.contains("no readable .env"),
            "{label}: {}",
            report.message
        );
        assert!(
            !report.message.contains("rolled back"),
            "{label}: {}",
            report.message
        );
        assert_eq!(
            fs::read_to_string(update_dir.join("deployment.json")).expect("deployment after"),
            deployment_before,
            "{label}"
        );
        assert!(
            fake.calls().is_empty(),
            "{label}: docker calls={:#?}",
            fake.calls()
        );
        assert!(!update_dir.join("scratch").exists(), "{label}");
    }
}

#[test]
fn rollback_health_failure_reports_rollback_failed_with_the_health_reason() {
    for (label, marker, expected_reason) in [
        (
            "rollback-unhealthy-controller",
            "unhealthy_controller",
            "controller health check failed: health status was `unhealthy` instead of `healthy`",
        ),
        (
            "rollback-unhealthy-broker",
            "unhealthy_broker",
            "broker health check failed: health status was `unhealthy` instead of `healthy`",
        ),
    ] {
        let fake = FakeDocker::new(label);
        let (tree, previous, new_master) = repo_with_previous_and_new(&format!("{label}-repo"));
        let update_dir = fake.update_dir();
        write_deployment(&update_dir, &previous);
        let deployment_before =
            fs::read_to_string(update_dir.join("deployment.json")).expect("deployment before");
        fake.mark("fail_up");
        fake.mark(marker);

        let output = fake.run_update(tree.path(), &update_dir);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{label}: stderr={}",
            stderr_of(&output)
        );
        let report = read_report(&update_dir);
        assert_eq!(report.status, Status::Failed, "{label}");
        assert_eq!(
            report.commit.as_deref(),
            Some(new_master.as_str()),
            "{label}"
        );
        assert_eq!(
            report.previous_commit.as_deref(),
            Some(previous.as_str()),
            "{label}"
        );
        assert_eq!(
            report.message,
            format!(
                "update to {} failed: new stack up failed; rollback to {} failed: {expected_reason}",
                &new_master[..7],
                &previous[..7]
            ),
            "{label}"
        );
        assert_eq!(
            fs::read_to_string(update_dir.join("deployment.json")).expect("deployment after"),
            deployment_before,
            "{label}"
        );
        assert!(!update_dir.join("scratch").exists(), "{label}");
        let calls = fake.calls();
        assert_eq!(
            calls
                .iter()
                .filter(|call| call.contains("[compose][up]"))
                .count(),
            2,
            "{label}: {calls:#?}"
        );
        assert!(
            calls
                .iter()
                .any(|call| call.contains("{{.State.Health.Status}}")),
            "{label}: {calls:#?}"
        );
    }
}

#[test]
fn failing_compose_logs_keeps_the_original_failure_reason() {
    let fake = FakeDocker::new("fail-logs");
    let (tree, previous, new_master) = repo_with_previous_and_new("fail-logs-repo");
    let update_dir = fake.update_dir();
    write_deployment(&update_dir, &previous);
    fake.mark("fail_up");
    fake.mark("fail_logs");

    let output = fake.run_update(tree.path(), &update_dir);
    assert_eq!(
        output.status.code(),
        Some(1),
        "stderr={}",
        stderr_of(&output)
    );
    let report = read_report(&update_dir);
    assert_eq!(report.status, Status::RolledBack);
    assert_eq!(report.commit.as_deref(), Some(new_master.as_str()));
    assert_eq!(report.previous_commit.as_deref(), Some(previous.as_str()));
    assert_eq!(
        report.message,
        format!(
            "update to {} failed: new stack up failed; rolled back to {}",
            &new_master[..7],
            &previous[..7]
        )
    );
    assert!(
        !report.message.contains("compose logs"),
        "{}",
        report.message
    );
    let log = read_log(&update_dir);
    assert!(
        log.contains("could not append the controller and broker logs: compose logs unavailable"),
        "{log}"
    );
    assert_eq!(read_deployment(&update_dir).commit, previous);
    assert!(!update_dir.join("scratch").exists());
}

#[test]
fn old_controller_id_failure_or_absence_is_tolerated_when_new_id_appears() {
    for (label, marker, log_fragment) in [
        (
            "old-id-fail",
            "fail_old_controller_id",
            "could not read the old controller container id",
        ),
        (
            "old-id-empty",
            "empty_old_controller_id",
            "the old controller container id was empty",
        ),
    ] {
        let fake = FakeDocker::new(label);
        let (tree, master) = master_repo(&format!("{label}-repo"), NEW_REPO_MARKER);
        let update_dir = fake.update_dir();
        fake.mark(marker);

        let output = fake.run_update(tree.path(), &update_dir);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{label}: stderr={}",
            stderr_of(&output)
        );
        let report = read_report(&update_dir);
        assert_eq!(report.status, Status::Succeeded, "{label}");
        assert_eq!(report.commit.as_deref(), Some(master.as_str()), "{label}");
        assert_eq!(report.previous_commit, None, "{label}");
        assert_eq!(read_deployment(&update_dir).commit, master, "{label}");
        let log = read_log(&update_dir);
        assert!(log.contains(log_fragment), "{label}: {log}");
        let calls = fake.calls();
        assert!(
            calls
                .iter()
                .any(|call| call.contains("{{.State.Health.Status}}")),
            "{label}: {calls:#?}"
        );
        assert!(!update_dir.join("scratch").exists(), "{label}");
    }
}

#[test]
fn gpu_overlay_config_selects_the_matching_compose_files_only_for_compose_up() {
    for (backend, overlay) in [
        ("vulkan", "compose.vulkan.yaml"),
        ("rocm", "compose.rocm.yaml"),
    ] {
        let fake = FakeDocker::new(&format!("overlay-{backend}"));
        let (tree, master) = master_repo(&format!("overlay-{backend}-repo"), "m");
        fake.write_config(&format!("[dictation]\ngpu = \"{backend}\"\n"));
        let update_dir = fake.update_dir();

        let output = fake.run_update(tree.path(), &update_dir);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{backend}: stderr={}",
            stderr_of(&output)
        );
        assert_eq!(read_report(&update_dir).status, Status::Succeeded);
        assert_eq!(read_deployment(&update_dir).commit, master);

        let calls = fake.calls();
        let expected_up = format!(
            "[compose][-f][compose.yaml][-f][{overlay}][up][-d][--build][--wait][--wait-timeout][120]"
        );
        let expected = [
            "[compose][--profile][updater][build][updater]".to_string(),
            "[inspect][--format][{{.Id}}][controller]".to_string(),
            expected_up,
            "[inspect][--format][{{.Id}}][controller]".to_string(),
            "[inspect][--format][{{.State.Health.Status}}][controller]".to_string(),
            "[inspect][--format][{{.State.Health.Status}}][broker]".to_string(),
        ];
        assert_eq!(calls.len(), expected.len(), "{backend}: calls={calls:#?}");
        for (call, fragment) in calls.iter().zip(&expected) {
            assert!(
                call.contains(fragment),
                "{backend}: call {call} missing {fragment}"
            );
        }
        assert!(
            calls
                .iter()
                .filter(|call| !call.contains("[compose][-f]"))
                .all(|call| !call.contains(overlay)),
            "{backend}: the overlay reached a non-up call: {calls:#?}"
        );
    }
}

#[test]
fn gpu_overlay_config_is_used_by_rollback_too() {
    let fake = FakeDocker::new("overlay-rollback");
    let (tree, previous, new_master) = repo_with_previous_and_new("overlay-rollback-repo");
    let update_dir = fake.update_dir();
    write_deployment(&update_dir, &previous);
    fake.write_config("[dictation]\ngpu = \"vulkan\"\n");
    fake.mark("fail_up");

    let output = fake.run_update(tree.path(), &update_dir);
    assert_eq!(
        output.status.code(),
        Some(1),
        "stderr={}",
        stderr_of(&output)
    );
    let report = read_report(&update_dir);
    assert_eq!(report.status, Status::RolledBack);
    assert_eq!(report.commit.as_deref(), Some(new_master.as_str()));
    assert_eq!(report.previous_commit.as_deref(), Some(previous.as_str()));

    let calls = fake.calls();
    let overlay_up = "[compose][-f][compose.yaml][-f][compose.vulkan.yaml][up][-d][--build][--wait][--wait-timeout][120]";
    let expected = [
        "[compose][--profile][updater][build][updater]".to_string(),
        "[inspect][--format][{{.Id}}][controller]".to_string(),
        overlay_up.to_string(),
        "[compose][logs][--no-color][--tail][200][controller][broker]".to_string(),
        "[compose][--profile][updater][build][updater]".to_string(),
        overlay_up.to_string(),
        "[inspect][--format][{{.State.Health.Status}}][controller]".to_string(),
        "[inspect][--format][{{.State.Health.Status}}][broker]".to_string(),
    ];
    assert_eq!(calls.len(), expected.len(), "calls={calls:#?}");
    for (call, fragment) in calls.iter().zip(&expected) {
        assert!(call.contains(fragment), "call {call} missing {fragment}");
    }
}

#[test]
fn malformed_or_unknown_dictation_gpu_fails_closed_before_docker_and_keeps_state() {
    for (label, body) in [
        ("unknown", "[dictation]\ngpu = \"cuda\"\n"),
        ("malformed", "dictation = { gpu = 1 }\n"),
        (
            "duplicate",
            "[dictation]\ngpu = \"vulkan\"\ngpu = \"rocm\"\n",
        ),
    ] {
        let fake = FakeDocker::new(&format!("bad-config-{label}"));
        let (tree, previous, new_master) =
            repo_with_previous_and_new(&format!("bad-config-{label}-repo"));
        let update_dir = fake.update_dir();
        write_deployment(&update_dir, &previous);
        let deployment_before =
            fs::read_to_string(update_dir.join("deployment.json")).expect("deployment before");
        fake.write_config(body);

        let output = fake.run_update(tree.path(), &update_dir);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{label}: stderr={}",
            stderr_of(&output)
        );
        let report = read_report(&update_dir);
        assert_eq!(report.status, Status::Failed, "{label}");
        assert_eq!(
            report.commit.as_deref(),
            Some(new_master.as_str()),
            "{label}"
        );
        assert_eq!(
            report.previous_commit.as_deref(),
            Some(previous.as_str()),
            "{label}"
        );
        assert!(
            report.message.contains("dictation") && report.message.contains("gpu"),
            "{label}: {}",
            report.message
        );
        assert!(
            report
                .message
                .contains(&fake.config_path().display().to_string()),
            "{label}: {}",
            report.message
        );
        assert_eq!(
            fs::read_to_string(update_dir.join("deployment.json")).expect("deployment after"),
            deployment_before,
            "{label}"
        );
        assert!(
            fake.calls().is_empty(),
            "{label}: calls={:#?}",
            fake.calls()
        );
        assert!(!update_dir.join("scratch").exists(), "{label}");
    }
}
