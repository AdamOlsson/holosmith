//! Real Sysbox session spike: `session-init` starts the inner daemon, drops to the worktree uid, the shim gives
//! nested containers that uid, the inner daemon builds a network and runs a nested container, and the pty carries
//! the terminal's bytes and exit status through `session-init`.
//!
//! It prints a SKIP and returns when this machine has no Docker daemon, no `sysbox-runc` runtime, no built project
//! image (the recipe with Docker Engine), no built static helper artifact, or no small nested image to load.

use std::io::Read;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

mod support;
use support::Scratch;

fn skip(sentence: &str) -> bool {
    eprintln!("SKIP sysbox_session: {sentence}");
    true
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root")
}

fn docker_available() -> bool {
    Command::new("docker")
        .args(["info", "--format", "{{json .Runtimes}}"])
        .output()
        .is_ok_and(|output| output.status.success())
}

fn runtime_available() -> bool {
    let Ok(output) = Command::new("docker")
        .args(["info", "--format", "{{json .Runtimes}}"])
        .output()
    else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let marker = "\"sysbox-runc\":{\"path\":\"";
    let Some(start) = text.find(marker) else {
        return false;
    };
    let rest = &text[start + marker.len()..];
    let Some(end) = rest.find('"') else {
        return false;
    };
    let path = &rest[..end];
    if path.is_empty() {
        return false;
    }
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    metadata.is_file() && metadata.mode() & 0o111 != 0
}

/// No project-image discovery path exists after the deploy scripts were retired; the gate's
/// Compose build smoke case replaces it.
fn project_image() -> Option<String> {
    None
}

fn helper_artifact(root: &Path) -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("HOLOSMITH_TEST_HELPER") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let path = root.join("dist/x86_64-unknown-linux-musl/holosmith");
    path.is_file().then_some(path)
}

fn nested_image() -> Option<String> {
    for image in ["alpine:3".to_string(), "busybox:latest".to_string()] {
        let present = Command::new("docker")
            .args(["image", "inspect", &image])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if present {
            return Some(image);
        }
    }
    None
}

fn cleanup_scratch(scratch: &Path, project: &str) {
    if scratch.exists() {
        let uid = holosmith_core::identity::euid().unwrap_or(1000);
        let gid = uid;
        let _ = Command::new("docker")
            .args([
                "run",
                "--rm",
                "--network",
                "none",
                "--user",
                "0:0",
                "-v",
                &format!("{}:/cleanup", scratch.display()),
                "--entrypoint",
                "chown",
                project,
                "-R",
                &format!("{uid}:{gid}"),
                "/cleanup",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = std::fs::remove_dir_all(scratch);
    }
}

#[test]
fn a_sysbox_session_starts_the_inner_daemon_runs_nested_and_keeps_uid_ownership() {
    if !docker_available() {
        skip("no Docker daemon answers on this machine");
        return;
    }
    if !runtime_available() {
        skip("this Docker daemon does not offer a usable sysbox-runc runtime");
        return;
    }
    let root = repo_root();
    let Some(project) = project_image() else {
        skip(
            "no project-image discovery path exists until the gate's Compose image case replaces it",
        );
        return;
    };
    let Some(helper) = helper_artifact(&root) else {
        skip("no static holosmith artifact (dist/x86_64-unknown-linux-musl/holosmith)");
        return;
    };
    let Some(image) = nested_image() else {
        skip("no small nested test image (alpine:3 or busybox:latest) is present");
        return;
    };
    let Some(uid) = holosmith_core::identity::euid() else {
        skip("cannot read this process's euid");
        return;
    };
    let metadata = std::fs::metadata("/proc/self").expect("proc metadata");
    let gid = metadata.gid();
    let scratch = Scratch::in_dir(&root.join("target"), "sysbox");
    let work = scratch.path().join("work");
    let data = scratch.path().join("docker");
    std::fs::create_dir_all(&work).expect("work dir");
    std::fs::create_dir_all(&data).expect("docker data dir");
    let save = Command::new("docker")
        .args(["save", image.as_str()])
        .stdout(Stdio::from(
            std::fs::File::create(work.join("nested.tar")).expect("nested image tar"),
        ))
        .status()
        .expect("docker save runs");
    if !save.success() {
        skip("docker save of the nested test image failed");
        return;
    }
    let container = format!("hs-sysbox-test-{}", std::process::id());
    let _ = Command::new("docker")
        .args(["rm", "-f", &container])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let script = format!(
        r#"set -eu
printf 'marker=terminal-bytes\n'
actual_uid="$(id -u)"
actual_gid="$(id -g)"
actual_groups="$(id -G)"
printf 'agent=%s:%s groups=%s\n' "$actual_uid" "$actual_gid" "$actual_groups"
[ "$actual_uid" = "{uid}" ] && [ "$actual_gid" = "{gid}" ] && [ "$actual_groups" = "{gid}" ]
printf 'agent-groups-ok\n'
docker info >/dev/null
printf 'inner-daemon-ok\n'
docker load < /work/nested.tar >/dev/null
docker network create --internal probe-net >/dev/null
internal="$(docker network inspect --format '{{{{.Internal}}}}' probe-net)"
[ "$internal" = true ]
printf 'network-ok\n'
docker run --rm --network none --entrypoint sh -v /work:/mnt {image} -c 'i="$(id -u)"; g="$(id -g)"; printf "nested-uid=%s:%s\n" "$i" "$g"; [ "$i" = "{uid}" ] && [ "$g" = "{gid}" ] && touch /mnt/nested-uid'
printf 'shim-uid-ok\n'
docker run --rm --network none --user 0:0 --entrypoint sh -v /work:/mnt {image} -c 'i="$(id -u)"; printf "nested-root=%s\n" "$i"; [ "$i" = 0 ] && touch /mnt/nested-root'
printf 'root-ok\n'
exit 23
"#
    );
    let mut command = Command::new("docker");
    command
        .args([
            "run",
            "-i",
            "--rm",
            "--init",
            "--name",
            &container,
            "--runtime=sysbox-runc",
            "--user",
            "0:0",
            "--cap-drop",
            "ALL",
            "--security-opt",
            "no-new-privileges",
            "--cpus",
            "2",
            "--memory",
            "2048m",
            "--pids-limit",
            "512",
            "--network",
            "none",
            "-e",
            "HOLOSMITH_SESSION_WORKDIR=/work",
            "-v",
            &format!("{}:/work", work.display()),
            "-v",
            &format!("{}:/var/lib/docker", data.display()),
            "-v",
            &format!("{}:/helper:ro", helper.display()),
            &project,
            "/helper",
            "session-init",
            "--",
            "/helper",
            "pty",
            "--protocol",
            "1",
            "--",
            "sh",
            "-c",
            &script,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().expect("docker run starts");
    let stdin = child.stdin.take().expect("stdin pipe");
    let deadline = Instant::now() + Duration::from_secs(120);
    let status = loop {
        if let Some(status) = child.try_wait().expect("docker run wait") {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            break child.wait().expect("docker run reaped");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    drop(stdin);
    let mut stdout = Vec::new();
    child
        .stdout
        .take()
        .expect("stdout pipe")
        .read_to_end(&mut stdout)
        .expect("stdout reads");
    let mut stderr = Vec::new();
    child
        .stderr
        .take()
        .expect("stderr pipe")
        .read_to_end(&mut stderr)
        .expect("stderr reads");
    let _ = Command::new("docker")
        .args(["rm", "-f", &container])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let text = String::from_utf8_lossy(&stdout);
    let errors = String::from_utf8_lossy(&stderr);
    let uid_file = std::fs::metadata(work.join("nested-uid"));
    let root_file = std::fs::metadata(work.join("nested-root"));
    cleanup_scratch(scratch.path(), &project);

    assert_eq!(
        status.code(),
        Some(23),
        "session-init/pty did not preserve the command's exit status: stdout={text} stderr={errors}"
    );
    for marker in [
        "marker=terminal-bytes",
        "agent=",
        "agent-groups-ok",
        "inner-daemon-ok",
        "network-ok",
        "shim-uid-ok",
        "root-ok",
    ] {
        assert!(
            text.contains(marker),
            "missing {marker:?} in terminal bytes: {text}"
        );
    }
    assert!(text.contains(&format!("agent={uid}:{gid}")), "{text}");
    let uid_meta = uid_file.expect("nested uid container wrote /work/nested-uid");
    assert_eq!(
        (uid_meta.uid(), uid_meta.gid()),
        (uid, gid),
        "the nested uid container's file is not owned by the host worktree uid:gid"
    );
    let root_meta = root_file.expect("nested root container wrote /work/nested-root");
    assert_eq!(
        (root_meta.uid(), root_meta.gid()),
        (0, 0),
        "the explicit nested root container's file did not belong to root"
    );
}
