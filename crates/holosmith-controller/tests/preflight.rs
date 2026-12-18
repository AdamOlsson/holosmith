//! The broker-backed preflight: the broker answers the daemon question; git and disk are the same checks.

use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use holosmith_controller::broker_client::UnixBroker;
use holosmith_controller::config::Config;
use holosmith_controller::preflight::{self, Check, Tools};
use holosmith_core::broker_protocol::{Reply, Request, read_frame, write_frame};

mod support;
use support::TempDir;

fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn shim(dir: &TempDir, name: &str, body: &str) -> std::path::PathBuf {
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).expect("the shim directory is creatable");
    let path = bin.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("a shim is writable");
    let mut permissions = std::fs::metadata(&path)
        .expect("the shim exists")
        .permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&path, permissions).expect("a shim is executable");
    path
}

fn git_shim(dir: &TempDir, version: &str) -> std::path::PathBuf {
    shim(dir, "git", &format!("echo 'git version {version}'"))
}

fn df_shim(dir: &TempDir, available_kb: u64) -> std::path::PathBuf {
    shim(
        dir,
        "df",
        &format!(
            "printf 'Filesystem 1024-blocks Used Available Capacity Mounted on\\n\
             /dev/mapper/root 1000000000 1 {available_kb} 1%% /\\n'"
        ),
    )
}

fn tools(dir: &TempDir, version: &str, available_kb: u64) -> Tools {
    Tools {
        git: git_shim(dir, version),
        df: df_shim(dir, available_kb),
        du: std::path::PathBuf::from("du"),
        openssl: std::path::PathBuf::from("openssl"),
    }
}

fn config(dir: &TempDir) -> Config {
    let data_root = dir.path().join("data");
    std::fs::create_dir_all(&data_root).expect("the data root is creatable");
    Config {
        data_root,
        ..Config::default()
    }
}

fn find(complaints: &[preflight::Complaint], check: Check) -> Option<&str> {
    complaints
        .iter()
        .find(|complaint| complaint.check == check)
        .map(|complaint| complaint.sentence.as_str())
}

/// A broker socket answering the ping with Pong (or a refusal).
fn fake_broker(
    data_root: &std::path::Path,
    reply_with: Option<(&'static str, &'static str)>,
) -> (UnixBroker, Arc<AtomicBool>) {
    let run = data_root.join("run");
    std::fs::create_dir_all(&run).expect("run dir");
    let socket = run.join("broker.sock");
    let listener = UnixListener::bind(&socket).expect("broker socket binds");
    let answered = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&answered);
    let refusal = reply_with.map(|(c, s)| (c.to_string(), s.to_string()));
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept()
            && let Ok(Some(request)) = read_frame::<_, Request>(&mut stream)
        {
            let reply = match refusal {
                Some((code, sentence)) => Reply::refused(request.id, code, sentence),
                None => Reply::pong(request.id),
            };
            let _ = write_frame(&mut stream, &reply);
            seen.store(true, Ordering::SeqCst);
        }
    });
    (UnixBroker::new(&socket), answered)
}

#[test]
fn a_machine_with_nothing_wrong_has_no_complaints() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("preflight-clean");
    let config = config(&dir);
    let (broker, answered) = fake_broker(&config.data_root, None);
    let complaints =
        preflight::check_via_broker(&config, &tools(&dir, "2.43.0", 480_000_000), &broker);
    assert!(
        complaints.is_empty(),
        "a clean machine complained: {complaints:?}"
    );
    assert!(
        answered.load(Ordering::SeqCst),
        "the broker was never asked"
    );
}

/// A live broker whose Docker adapter refuses, so the controller sees the broker up and the daemon down.
fn broker_with_docker_down(config: &Config) -> UnixBroker {
    let run = config.data_root.join("run");
    std::fs::create_dir_all(&run).expect("run dir");
    let socket = run.join("broker.sock");
    let listener = UnixListener::bind(&socket).expect("broker socket binds");
    let helper = config.data_root.join("helper");
    std::fs::write(&helper, "#!/bin/sh\nexit 0\n").expect("helper");
    let settings = holosmith_broker::Settings::new(config.clone(), helper);
    let docker = holosmith_broker::docker::FakeDocker::new();
    docker.fail_next("connection refused");
    let broker = holosmith_broker::Broker::new(settings, Arc::new(docker));
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept()
            && let Ok(Some(request)) = read_frame::<_, Request>(&mut stream)
        {
            let reply = broker.handle(request);
            let _ = write_frame(&mut stream, &reply);
        }
    });
    UnixBroker::new(&socket)
}

#[test]
fn a_live_broker_with_a_dead_docker_daemon_is_a_daemon_complaint_not_a_broker_one() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("preflight-daemon-down");
    let config = config(&dir);
    let broker = broker_with_docker_down(&config);
    let complaints =
        preflight::check_via_broker(&config, &tools(&dir, "2.43.0", 480_000_000), &broker);
    assert_eq!(
        complaints.len(),
        1,
        "only the docker daemon is wrong here: {complaints:?}"
    );
    let docker = find(&complaints, Check::Docker).expect("a dead daemon is a complaint");
    assert!(docker.contains("Docker daemon"), "{docker}");
    assert!(docker.contains("start the daemon"), "{docker}");
    assert!(
        !docker.contains("start the broker"),
        "the broker answered, so its sentence must not blame the broker: {docker}"
    );
}

#[test]
fn a_missing_broker_is_one_sentence_naming_the_fix() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("preflight-no-broker");
    let config = config(&dir);
    let broker = UnixBroker::new(config.data_root.join("run/broker.sock"));
    let complaints =
        preflight::check_via_broker(&config, &tools(&dir, "2.43.0", 480_000_000), &broker);
    assert_eq!(
        complaints.len(),
        1,
        "only the broker is wrong here: {complaints:?}"
    );
    let docker = find(&complaints, Check::Docker).expect("an absent broker is a complaint");
    assert!(
        docker.contains("start the broker") && docker.contains("data root"),
        "the sentence names no fix: {docker}"
    );
}

#[test]
fn an_old_git_and_a_full_disk_are_both_reported_at_once() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("preflight-two");
    let config = config(&dir);
    let (broker, _) = fake_broker(&config.data_root, None);
    let complaints =
        preflight::check_via_broker(&config, &tools(&dir, "2.34.1", 1_024_000), &broker);
    assert_eq!(
        complaints.len(),
        2,
        "one of the two failures was swallowed: {complaints:?}"
    );
    let git = find(&complaints, Check::Git).expect("git 2.34 is too old");
    assert!(git.contains("2.38") && git.contains("upgrade"), "{git}");
    let disk = find(&complaints, Check::Disk).expect("1 GB is under the 20 GB default");
    assert!(disk.contains("min_free_gb"), "{disk}");
}

#[test]
fn a_git_that_cannot_be_run_is_a_complaint_and_not_a_pass() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("preflight-no-git");
    let config = config(&dir);
    let (broker, _) = fake_broker(&config.data_root, None);
    let complaints = preflight::check_via_broker(
        &config,
        &Tools {
            git: dir.file("no-such-git"),
            df: df_shim(&dir, 480_000_000),
            du: std::path::PathBuf::from("du"),
            openssl: std::path::PathBuf::from("openssl"),
        },
        &broker,
    );
    assert_eq!(
        complaints.len(),
        1,
        "only git is wrong here: {complaints:?}"
    );
    let git = find(&complaints, Check::Git).expect("a git that cannot run is a complaint");
    assert!(git.contains("install git"), "{git}");
}

#[test]
fn a_broker_whose_daemon_refused_is_a_complaint() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("preflight-bad-broker");
    let config = config(&dir);
    let (broker, _) = fake_broker(
        &config.data_root,
        Some(("docker_failed", "the daemon did not answer")),
    );
    let complaints =
        preflight::check_via_broker(&config, &tools(&dir, "2.43.0", 480_000_000), &broker);
    let docker = find(&complaints, Check::Docker).expect("a refused daemon is a complaint");
    assert!(docker.contains("did not answer"), "{docker}");
}

#[test]
fn the_check_word_leads_every_sentence() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("preflight-words");
    let config = config(&dir);
    let broker = UnixBroker::new(config.data_root.join("run/absent.sock"));
    let complaints =
        preflight::check_via_broker(&config, &tools(&dir, "2.20.1", 480_000_000), &broker);
    assert_eq!(complaints.len(), 2, "{complaints:?}");
    for complaint in &complaints {
        assert_eq!(
            complaint.to_string(),
            format!("{}: {}", complaint.check, complaint.sentence),
            "a sentence does not name its check"
        );
    }
}
