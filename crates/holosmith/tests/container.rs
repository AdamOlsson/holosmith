//! V1 — the hardened `.git` mounts, measured against a real daemon.
//!
//! `tests/container.rs` is the only *test* that runs a real container (the gate's two cases do too), and it exists because
//! spec item 1's mounts are a claim about the kernel rather than about our code: three writes must fail,
//! three git commands must work, and a scripted check is the only thing that can say so. The story calls
//! this the **V1 gate**.
//!
//! Two environment facts shape it, and both were measured (ADR-0035):
//!
//! - **The daemon resolves host paths in the host's mount namespace, and a bind-mounted path is only
//!   visible to it when it is a real host directory.** A `TempDir` under `/tmp` is not: in a sandbox whose
//!   `/tmp` is a tmpfs, `docker run -v /tmp/...` silently creates an empty root-owned directory instead
//!   of mounting anything, and every assertion then fails for a reason that has nothing to do with V1.
//!   The scratch repository therefore lives under the workspace's `target/`, which is the same directory
//!   the compiler writes to and is a real host path wherever `cargo test` runs.
//! - **The properties are asserted where they are observable, not in English.** A refused write is the
//!   file's absence *on the host*, a refused rename is the mount point still being there, and a working
//!   commit is the branch's head moving in the host's repository. Docker's and git's sentences are
//!   reported in the failure message, never parsed.
//!
//! The test **skips** — one printed line, no failure — when there is no daemon or no image, because a
//! machine without Docker is a supported machine (a hub, spec item 10 §6) and `cargo test` must stay green
//! there. `scripts/verify.sh`'s `case_container_mounts` is the same check for the gate, and it skips the
//! same way; neither may be the *only* proof, which is why both exist.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use holosmith::backend::{DockerBackend, Provisioned, SessionBackend, Step};
use holosmith::config::LinearMcp;
use holosmith::container::{
    ContainerSettings, GIT_CONFIG_ENV, GIT_CONFIG_FILE, Limits, Mount, Mounts, PROXY_ALIAS,
    PROXY_NAME, SessionContainer, Source, network_name,
};
use holosmith::docker::Docker;
use holosmith::sessions::{Session, Status};
use holosmith::worktree::{Retained, Worktree};

/// The session ids the tests use: 16 lowercase hex, the shape the database generates (ADR-0011).
///
/// Two of them, because two tests run at once in one process and a container name or a network name is
/// `s_<id>`/`agents_<id>`: one id for V1's probe and one for the container run.
const ID_V1: &str = "0123456789abcdef";
const ID_RUN: &str = "fedcba9876543210";
const ID_RESUME: &str = "aaaabbbbccccdddd";
const ID_START: &str = "1111222233334444";
const ID_RACE: &str = "9999888877776666";
const ID_PROXY: &str = "5555666677778888";
const ID_AUTHOR: &str = "13579bdf2468ace0";
const ID_LAUNCH: &str = "abcdefabcdefabcd";
const ID_KILLED: &str = "abcdefabcdefabce";

/// A scratch repository under the workspace's `target/`, which the daemon can see.
///
/// Removed by [`Scratch::drop`] unless `HOLOSMITH_KEEP_SCRATCH` is set, which is what to do when a
/// failure needs looking at.
struct Scratch {
    path: PathBuf,
    id: &'static str,
}

impl Scratch {
    fn new(label: &str, id: &'static str) -> Self {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .canonicalize()
            .expect("the workspace root resolves");
        let path = workspace
            .join("target")
            .join(format!("container-v1-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the scratch directory is creatable");
        Self { path, id }
    }

    fn repository(&self) -> PathBuf {
        self.path.join("holosmith")
    }

    /// A project repository with one commit in it, and a session worktree on `agent/<ID>`.
    fn project(&self) -> PathBuf {
        let repository = self.repository();
        std::fs::create_dir_all(&repository).expect("the repository is creatable");
        for arguments in [
            vec!["init", "--quiet", "-b", "main", "."],
            vec![
                "-c",
                "user.name=verify",
                "-c",
                "user.email=verify@example",
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                "the first commit",
            ],
        ] {
            let output = git(&repository, &arguments);
            assert!(
                output.status.success(),
                "git {arguments:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let worktree = Worktree::of(&self.path, "holosmith", self.id);
        let output = git(
            &repository,
            &[
                "worktree",
                "add",
                "-b",
                &worktree.branch,
                &worktree.path.to_string_lossy(),
                "HEAD",
            ],
        );
        assert!(
            output.status.success(),
            "git worktree add failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        worktree.path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if std::env::var_os("HOLOSMITH_KEEP_SCRATCH").is_none() {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

/// Remove a container by name, ignoring "no such container" (does this before every start; until
/// then a container a failed run left behind keeps the name, which is measured: the first V1 run
/// failed its second attempt with "the container name is already in use").
fn rm_container(name: &str) {
    let _ = Command::new("docker")
        .args(["rm", "--force", name])
        .output();
}

fn git(repository: &Path, arguments: &[&str]) -> Output {
    Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(arguments)
        .output()
        .expect("git runs")
}

/// The helper a container can actually run: a **static** artifact, or where to get one.
///
/// A container's image is not this host, so the helper the session mounts has to be the release's own static file
/// (`scripts/build.sh` writes `dist/<triple>/holosmith`) rather than the debug build `cargo test` links: that one is
/// dynamically linked against this host's glibc, and a Debian-based image answers
/// `weak version 'GLIBC_2.39' not found`. `HOLOSMITH_TEST_HELPER` names one elsewhere. `None` is a `SKIP` with the
/// sentence below, because a tree that has not built its artifact has nothing a container can run — the gate's own
/// measurement of the same fact is the smoke run, whose session is the built artifact on a terminal.
fn static_helper() -> Option<PathBuf> {
    if let Some(named) = std::env::var_os("HOLOSMITH_TEST_HELPER") {
        return Some(PathBuf::from(named));
    }
    let triple = holosmith::builder::default_target().ok()?;
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("dist")
        .join(triple)
        .join("holosmith");
    path.is_file().then(|| path.canonicalize().unwrap_or(path))
}

/// A stand-in for the terminal's helper: a program the image can run that does not exit.
///
/// A session's container runs the helper as its main process, so the container lives exactly as long as that process
/// does (ADR-0137). The tests below measure the container's **shape** — mounts, capabilities, names, `docker inspect`,
/// `docker exec` — and for that a main process that stays up is all they need: a `#!/bin/sh` that `exec`s `sleep`, bound
/// at the path the sixth mount binds, which is V1's "bind a probe over the command" precedent. Nothing here claims it
/// is the product's helper: the launch itself is
/// `the_helper_is_the_main_process_and_pi_quits_or_is_killed_inside_it`'s, with the static artifact.
///
/// `dir` must be a path the daemon can see, which is why it is the scratch root under `target/`.
fn stand_in_helper(dir: &Path) -> PathBuf {
    let path = dir.join("helper");
    std::fs::write(&path, "#!/bin/sh\nexec sleep 300\n").expect("the stand-in is writable");
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("the stand-in is executable");
    path
}

/// The image the V1 container runs. `<image>` is what a deployed machine has (item 10 §3); the default
/// names the image this repository's own development machine carries.
fn image() -> String {
    std::env::var("HOLOSMITH_TEST_IMAGE").unwrap_or_else(|_| "pi-agent:local".to_string())
}

/// The daemon answers, or this test says so once and returns.
fn ready() -> bool {
    let daemon = Command::new("docker")
        .args(["info", "--format", "{{.ServerVersion}}"])
        .output()
        .is_ok_and(|output| output.status.success());
    if !daemon {
        eprintln!(
            "SKIP tests/container.rs: no Docker daemon answers (V1 is case_container_mounts)"
        );
        return false;
    }
    let image = image();
    let present = Command::new("docker")
        .args(["image", "inspect", &image])
        .output()
        .is_ok_and(|output| output.status.success());
    if !present {
        eprintln!("SKIP tests/container.rs: no image {image} (V1 is case_container_mounts)");
    }
    present
}

fn session(id: &str) -> Session {
    Session {
        id: id.to_string(),
        project: "holosmith".to_string(),
        model: "claude-sonnet-4.5".to_string(),
        thinking: "high".to_string(),
        worktree: String::new(),
        base_commit: None,
        status: Status::Starting,
        status_reason: None,
        status_fetch: None,
        client_key: None,
        network: false,
        created_at: 1_760_000_000,
        last_active_at: 1_760_000_000,
        stopped_at: None,
        usage_in: 0,
        usage_out: 0,
    }
}

/// The machine's container settings for `projects_root`, with the defaults' limits.
fn settings(projects_root: &Path) -> ContainerSettings {
    ContainerSettings {
        projects_root: projects_root.to_path_buf(),
        // The agent's directory is `<data>/sessions/<id>/pi-home` and it is a mount source, so the daemon
        // has to be able to see it: the scratch root is under `target/` for that reason (ADR-0035).
        data_root: projects_root.join("data"),
        image: image(),
        docker_host: None,
        limits: Limits::default(),
        container_prefix: String::new(),
        network_prefix: String::new(),
        mcp: LinearMcp::Off,
        agent_config: holosmith::config::Agent::default(),
    }
}

/// The container the mount rule describes, for `projects_root`.
fn container(projects_root: &Path, id: &str) -> SessionContainer {
    SessionContainer::of(&settings(projects_root), &session(id))
        .expect("a project with no recipe runs the base image")
}

/// The script the container runs: the six V1 outcomes, each reported as `name=exit-code`.
///
/// Every command's output is discarded, so the test asserts exit codes and host-side effects rather
/// than parsing an English sentence from a tool version nobody pinned.
fn probe(mounts: &Mounts) -> String {
    let git_dir = mounts.git_dir.host.display();
    format!(
        "set -u\n\
         id -u 2>/dev/null || echo missing\n\
         ( echo x > {git_dir}/hooks/pre-commit ) >/dev/null 2>&1; echo hooks_write=$?\n\
         ( echo '# x' >> {git_dir}/config ) >/dev/null 2>&1; echo config_append=$?\n\
         ( mv {git_dir}/hooks {git_dir}/hooks2 ) >/dev/null 2>&1; echo hooks_rename=$?\n\
         git -c user.email=verify@example -c user.name=verify commit --quiet --allow-empty \
           -m 'the second commit' >/dev/null 2>&1; echo commit=$?\n\
         ( echo x > second.txt && git add second.txt && \
           git -c user.email=verify@example -c user.name=verify commit --quiet \
             -m 'a file commit' ) >/dev/null 2>&1; echo commit_file=$?\n\
         git branch agent/v1-probe >/dev/null 2>&1; echo branch=$?\n\
         git worktree list; echo worktree_list=$?\n\
         command -v mount >/dev/null 2>&1 && command -v umount >/dev/null 2>&1 \
           && echo tools=present || echo tools=missing\n\
         mount -o remount,rw / >/dev/null 2>&1; echo remount=$?\n\
         umount /work >/dev/null 2>&1; echo umount=$?\n"
    )
}

/// `name=value` lines from the container's stdout, plus everything that was not one.
fn reported(stdout: &str) -> (Vec<(String, String)>, Vec<String>) {
    let mut pairs = Vec::new();
    let mut rest = Vec::new();
    for line in stdout.lines() {
        match line.split_once('=') {
            // A name is a word; the value is whatever the probe printed (an exit code, or `present`). `git
            // worktree list`'s lines have no `=` at all, which is how they end up in `rest`.
            Some((name, value))
                if !name.is_empty()
                    && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    && !value.is_empty() =>
            {
                pairs.push((name.to_string(), value.to_string()))
            }
            _ => rest.push(line.to_string()),
        }
    }
    (pairs, rest)
}

#[test]
fn v1_holds_the_hardened_git_mounts_answer_the_way_spec_item_one_says() {
    if !ready() {
        return;
    }
    let scratch = Scratch::new("v1", ID_V1);
    let worktree = scratch.project();
    let container = container(&scratch.path, ID_V1);
    let mounts = container.mounts.clone();

    // The agent's directory is a mount source, and the container step is what makes it; V1
    // never provisions, so it makes it here.
    std::fs::create_dir_all(&mounts.agent.host).expect("the agent directory is creatable");

    // The mount check the container step asks before it creates anything: all six sources are there, of
    // the kind their mount needs, because `docker run -v` would create a missing one as an empty
    // directory and mount nothing.
    mounts
        .check()
        .expect("the six mount sources exist on a real worktree");
    assert_eq!(mounts.config.source, Source::File);
    let config_before =
        std::fs::read_to_string(&mounts.config.host).expect("the config is readable");

    // The run vector now names the session's own network, so V1's container joins a real one:
    // `--internal`, created by the same helper the backend's network step uses.
    let docker = Docker::new(None);
    docker
        .create_internal_network(&container.network)
        .expect("the session network is creatable");
    // Spec item 2's first bullet, measured rather than assumed: the network a session joins is `internal`.
    // The self-test proves the *machine* honours it; this proves the flag is on the session's own network.
    //
    // Only the flag, because the gateway field lies about reachability: an `--internal` network still reports
    // an IPAM gateway (measured here — `172.21.0.1`), it simply has no route to it. That is *why* probes
    // instead of reading flags, and an assertion on the gateway would be an assertion on a number Docker makes
    // up either way.
    assert_eq!(
        docker
            .inspect(&container.network, "{{.Internal}}")
            .expect("the session network is inspectable"),
        "true",
        "a session network must be internal, or it has a route to the host"
    );
    rm_container(&container.name);
    // The production vector is detached (the container step does not hold a process open until);
    // V1 needs the container's stdout, so the same vector runs attached.
    let mut arguments: Vec<String> = container
        .run_args(false)
        .into_iter()
        // V1 needs the container's own stdout, so the same vector runs attached.
        .filter(|argument| argument != "--detach")
        .collect();
    // …and the placeholder command is the agent step's, not V1's: the vector is cut after the image, which
    // is the boundary the container module documents, and the probe replaces what runs.
    let image = arguments
        .iter()
        .position(|argument| argument == &container.image)
        .expect("the run vector names its image");
    arguments.truncate(image + 1);
    arguments.push("sh".to_string());
    arguments.push("-c".to_string());
    arguments.push(probe(&mounts));
    let output = Command::new("docker")
        .args(&arguments)
        .output()
        .expect("docker runs");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    rm_container(&container.name);
    assert!(
        output.status.success(),
        "the container did not run: {stderr}\nstdout: {stdout}"
    );
    let (pairs, rest) = reported(&stdout);
    let exit = |name: &str| -> String {
        pairs
            .iter()
            .find(|(reported, _)| reported == name)
            .map(|(_, value)| value.clone())
            .unwrap_or_else(|| panic!("the container did not report {name}: {stdout}"))
    };

    // The three writes spec item 1 says must fail. Each is a non-zero exit, and the host is where the
    // consequence is observable.
    for refused in ["hooks_write", "config_append", "hooks_rename"] {
        assert_ne!(exit(refused), "0", "{refused} was allowed: {stdout}");
    }
    assert!(
        !mounts.hooks.host.join("pre-commit").exists(),
        "a hook reached the host: {}",
        mounts.hooks.host.display()
    );
    assert_eq!(
        std::fs::read_to_string(&mounts.config.host).expect("the config is readable"),
        config_before,
        "the repository's config was rewritten through a read-only mount"
    );
    assert!(
        mounts.hooks.host.is_dir(),
        "the hooks directory was moved out from under the host"
    );

    // The three commands spec item 1 says must work: a commit (an empty one and one that writes a file,
    // because `add` plus `commit` touches `index` and `objects`, which only the writable `.git` gives).
    for worked in ["commit", "commit_file", "branch", "worktree_list"] {
        assert_eq!(
            exit(worked),
            "0",
            "{worked} failed inside the container: {stdout}"
        );
    }
    assert!(
        worktree.join("second.txt").is_file(),
        "the file the container committed is not on the host's worktree"
    );
    let log = git(
        &scratch.repository(),
        &["log", "--format=%s", &format!("agent/{ID_V1}")],
    );
    let log = String::from_utf8_lossy(&log.stdout).into_owned();
    assert!(
        log.contains("a file commit") && log.contains("the second commit"),
        "the host's branch does not have the container's commits: {log}"
    );
    let branches = git(
        &scratch.repository(),
        &["branch", "--list", "agent/v1-probe"],
    );
    assert!(
        String::from_utf8_lossy(&branches.stdout).contains("agent/v1-probe"),
        "the branch the container created is not in the host's repository"
    );
    let listed = rest.join("\n");
    assert!(
        listed.contains(&worktree.display().to_string()),
        "`git worktree list` did not name the worktree at {}: {listed}",
        worktree.display()
    );

    // The process is not root: the image's own user runs the agent, and the flag list says so
    // without a `--user` that would have to guess the mapping (the container module's doc). A missing `id`
    // prints `missing` and fails here, rather than being read as a uid that happens not to be zero.
    let uid = stdout
        .lines()
        .find(|line| !line.contains('=') && !line.trim().is_empty())
        .unwrap_or_else(|| panic!("the container did not report its uid: {stdout}"));
    assert!(
        uid.trim().parse::<u32>().is_ok(),
        "the container's uid is not a number, so \"not root\" proves nothing: {uid}"
    );
    assert_ne!(uid.trim(), "0", "the agent runs as root: {stdout}");

    // And the two privileged operations `--cap-drop ALL` is there to refuse. 127 is "no such file", which
    // is a missing tool rather than a refused mount, so it fails instead of passing for the wrong reason.
    assert_eq!(
        exit("tools"),
        "present",
        "the image has no mount/umount, so this clause cannot be measured: {stdout}"
    );
    for refused in ["remount", "umount"] {
        let code = exit(refused);
        assert_ne!(code, "0", "{refused} was allowed: {stdout}");
        assert_ne!(
            code, "127",
            "{refused} is not a program in this image: {stdout}"
        );
    }
    assert!(
        docker.remove_network(&container.network),
        "the network went away"
    );
}

#[test]
fn a_commits_author_is_the_builds_and_a_plain_git_commit_works_in_the_container() {
    // The container has the repository and, until this story, no git author: `git var GIT_AUTHOR_IDENT` in
    // a session's image answered `Author identity unknown`, so every `git commit` an agent made failed until it passed
    // `-c user.name=… -c user.email=…` itself. The measurement is a commit with **no** `-c` and no
    // `GIT_AUTHOR_*`/`GIT_COMMITTER_*` in the environment, and its author read back out of `git log` — the file's
    // text on its own would only prove that a file was written (ADR-0103).
    //
    // The second half is a *resume*: the file is written on every start rather than seeded with the directory, so a
    // session the first container left behind commits with the same author after its container is replaced. Both
    // launches get the same environment read below, so neither can pass for an author its image supplied instead.
    if !ready() {
        return;
    }
    let runtime = runtime();
    let scratch = Scratch::new("author", ID_AUTHOR);
    scratch.project();
    let settings = settings(&scratch.path);
    let helper = stand_in_helper(&scratch.path);
    let backend = DockerBackend::for_test(settings.clone()).with_helper(&helper);
    let docker = settings.docker();
    let session = session(ID_AUTHOR);
    let container = SessionContainer::of_named(&settings, &session, &helper)
        .expect("a project with no recipe runs the base image");
    rm_container(&container.name);
    docker.remove_network(&container.network);

    start(&runtime, &backend, &session);
    assert_the_launch_names_the_author_file_and_no_other_author(&docker, &container);
    let committed = exec(
        &container.name,
        "cd /work && git commit --quiet --allow-empty -m 'the author is the build' && \
         git log -1 --format='%an <%ae>'",
    );
    // The line is the evidence and the assertion is the fact: this is what `git log` answers for a commit the
    // container made on its own.
    println!("the container's last commit: {committed}");
    assert_eq!(
        committed, "holosmith <holosmith@localhost>",
        "a plain `git commit` in the container does not carry the build's author"
    );

    // The same after a resume: a new container, the same file, the same author.
    runtime.block_on(async {
        backend.stop(&session).await.expect("a stop works");
    });
    assert!(
        wait_gone(&docker, &container.name),
        "`--rm` left the container behind for two seconds"
    );
    start(&runtime, &backend, &session);
    assert_the_launch_names_the_author_file_and_no_other_author(&docker, &container);
    let resumed = exec(
        &container.name,
        "cd /work && echo second > second.txt && git add second.txt && \
         git commit --quiet -m 'the resumed container commits too' && \
         git log -1 --format='%an <%ae>'",
    );
    println!("the resumed container's last commit: {resumed}");
    assert_eq!(
        resumed, "holosmith <holosmith@localhost>",
        "a resumed session's commit does not carry the build's author"
    );

    runtime.block_on(async {
        backend
            .delete(&session, &Retained::nothing())
            .await
            .expect("the teardown works");
    });
}

/// The limits the run test asks for: deliberately *not* the defaults, so "the limits come from config" is
/// what the assertions prove.
const TEST_LIMITS: Limits = Limits {
    cpus: 1,
    memory_mb: 512,
    pids: 64,
};

#[test]
fn the_container_step_runs_a_limited_container_with_no_way_out() {
    if !ready() {
        return;
    }
    let scratch = Scratch::new("run", ID_RUN);
    scratch.project();
    let settings = ContainerSettings {
        projects_root: scratch.path.clone(),
        data_root: scratch.path.join("data"),
        image: image(),
        docker_host: None,
        limits: TEST_LIMITS,
        container_prefix: String::new(),
        network_prefix: String::new(),
        mcp: LinearMcp::Off,
        agent_config: holosmith::config::Agent::default(),
    };
    let helper = stand_in_helper(&scratch.path);
    let backend = DockerBackend::for_test(settings.clone()).with_helper(&helper);
    let docker = settings.docker();
    let session = session(ID_RUN);
    let container = SessionContainer::of_named(&settings, &session, &helper)
        .expect("a project with no recipe runs the base image");
    rm_container(&container.name);
    docker.remove_network(&container.network);

    // The two steps, through the real backend: the network first (a container cannot join one that is not
    // there), then the container. Both are the shipped implementation, not a copy of its arguments.
    let runtime = runtime();
    runtime.block_on(async {
        assert_eq!(
            backend
                .provision(&session, Step::Network, None)
                .await
                .expect("the network step works"),
            Provisioned::Nothing
        );
        assert_eq!(
            backend
                .provision(&session, Step::Container, None)
                .await
                .expect("the container step works"),
            Provisioned::Nothing
        );
    });
    assert_eq!(container.network, network_name("", ID_RUN));
    assert!(
        wait_running(&docker, &container.name),
        "the container the step launched never came up"
    );

    // Everything spec item 6 and the acceptance name, read out of `docker inspect` — the only place a
    // running container's real configuration is visible.
    let field = |format: &str| {
        docker
            .inspect(&container.name, format)
            .unwrap_or_else(|error| panic!("docker inspect {format}: {error}"))
    };
    assert_eq!(
        field("{{.State.Status}}"),
        "running",
        "the container is not running"
    );
    assert_eq!(field("{{.Config.WorkingDir}}"), "/work");
    assert_eq!(field("{{.Config.Image}}"), image());
    assert!(
        field("{{.Config.Env}}").contains(&format!("HS_SESSION_ID={ID_RUN}")),
        "the session id is not in the container's environment"
    );
    // Spec item 6's run line: `--rm --init`, and the network it joins is its own.
    assert_eq!(field("{{.HostConfig.AutoRemove}}"), "true", "`--rm`");
    assert_eq!(field("{{.HostConfig.Init}}"), "true", "`--init`");
    assert_eq!(field("{{.HostConfig.NetworkMode}}"), container.network);
    // The hardening spec item 1 and V1 depend on.
    assert_eq!(field("{{.HostConfig.Privileged}}"), "false");
    assert_eq!(
        field("{{len .HostConfig.CapAdd}}"),
        "0",
        "a capability was added"
    );
    assert!(
        field("{{.HostConfig.CapDrop}}").contains("ALL"),
        "capabilities are not dropped: {}",
        field("{{.HostConfig.CapDrop}}")
    );
    assert!(
        field("{{.HostConfig.SecurityOpt}}").contains("no-new-privileges"),
        "no-new-privileges is missing: {}",
        field("{{.HostConfig.SecurityOpt}}")
    );
    // The limits, from the config rather than from the image or the defaults.
    assert_eq!(
        field("{{.HostConfig.NanoCpus}}"),
        (u64::from(TEST_LIMITS.cpus) * 1_000_000_000).to_string()
    );
    assert_eq!(
        field("{{.HostConfig.Memory}}"),
        (TEST_LIMITS.memory_mb * 1024 * 1024).to_string()
    );
    assert_eq!(
        field("{{.HostConfig.PidsLimit}}"),
        TEST_LIMITS.pids.to_string()
    );
    // No way out: no socket, no host network, and the six mounts and nothing else. The sixth is this
    // process's own binary — the helper a session's terminal runs on — mounted read-only.
    let binds = field("{{.HostConfig.Binds}}");
    assert!(
        !binds.contains("docker.sock"),
        "the Docker socket is mounted into the session: {binds}"
    );
    assert_eq!(
        field("{{len .HostConfig.Binds}}"),
        "6",
        "the mounts are not the four, the agent directory and the helper: {binds}"
    );
    assert!(
        binds.contains(&format!(
            "{}:{}:ro",
            container.mounts.helper.host.display(),
            container.mounts.helper.at.display()
        )),
        "the helper's binary is not mounted read-only at its own path: {binds}"
    );
    assert_ne!(field("{{.HostConfig.NetworkMode}}"), "host");
    assert_eq!(
        field("{{.HostConfig.PidMode}}"),
        "",
        "the container shares the host's pid namespace"
    );

    // A demo of this story is this line plus the assertions above: the facts a `docker inspect` shows.
    println!(
        "container {}: image={} network={} cpus={} memory={}m pids={} caps=drop-all add=0 \
         privileged=false no-new-privileges=true workdir=/work auto-remove=true init=true binds={}",
        container.name,
        image(),
        container.network,
        TEST_LIMITS.cpus,
        TEST_LIMITS.memory_mb,
        TEST_LIMITS.pids,
        field("{{len .HostConfig.Binds}}"),
    );

    // The teardown the delete flow and a failed provision both use, and the promise both make: the
    // container and the network go away, and asking twice is not a failure.
    runtime.block_on(async {
        backend
            .delete(&session, &Retained::nothing())
            .await
            .expect("the delete removes what the session owns");
    });
    assert!(
        !docker.container_exists(&container.name),
        "the container outlived the delete"
    );
    assert!(
        !docker.succeeds(&["network", "inspect", &container.network]),
        "the network outlived the delete"
    );
}

/// A runtime for the tests that drive the backend's `async` methods.
///
/// Every test holds **one** for its whole body, and that is not tidiness: the container step
/// spawns the agent and the tasks that read its pipes, so the container lives exactly as long as the
/// runtime that launched it. A per-call runtime dropped the agent (and with it the container, through
/// `--rm`) the moment the step returned — measured: `docker inspect` then said "no such object".
fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .expect("a runtime is buildable")
}

/// A started session: network and container through the real backend, and the container is up.
///
/// `start` waits for the container rather than returning when the step does: the container
/// step *spawns* the attached `docker run` and returns, and the daemon creates the container a moment later
/// (measured here at several seconds — far longer than the step). A test that inspected straight after the
/// step read "no such object" and called it a bug in the backend.
fn start(runtime: &tokio::runtime::Runtime, backend: &DockerBackend, session: &Session) {
    runtime.block_on(async {
        backend
            .provision(session, Step::Network, None)
            .await
            .expect("the network step works");
        backend
            .provision(session, Step::Container, None)
            .await
            .expect("the container step works");
    });
    let docker = Docker::new(None);
    assert!(
        wait_running(&docker, &format!("s_{}", session.id)),
        "the container the step launched never came up"
    );
}

/// Wait until a container of this name is running, up to thirty seconds.
///
/// The bound is generous on purpose: the daemon creates the container after `docker run` has answered the
/// CLI's request, and on a loaded machine that has been measured at several seconds.
fn wait_running(docker: &Docker, name: &str) -> bool {
    for _ in 0..600 {
        if docker
            .inspect(name, "{{.State.Status}}")
            .is_ok_and(|status| status == "running")
        {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    false
}

/// Wait for a container to be gone, up to two seconds.
///
/// `--rm` removes a container when it exits, and the daemon does that *after* `docker stop` has answered —
/// measured, and the reason spec item 6 asks for `rm -f` before every start rather than trusting the flag.
/// A test that reads `container_exists` the instant a stop returns races that removal (this test did, one
/// run in three).
fn wait_gone(docker: &Docker, name: &str) -> bool {
    for _ in 0..100 {
        if !docker.container_exists(name) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    false
}

/// The launch's environment names the commit author's file, and holds no other author.
///
/// The commit beside this read is evidence only if nothing else could have answered for the author: an image that
/// baked a `/etc/gitconfig`, or that set `GIT_AUTHOR_*`/`GIT_COMMITTER_*`, would turn the case green with
/// `GIT_CONFIG_GLOBAL` doing nothing — the alternative ADR-0103 rejects because `cargo test` could then no longer
/// see the mechanism at all. The name is asserted once, because Docker resolves a duplicated `--env` last-wins.
fn assert_the_launch_names_the_author_file_and_no_other_author(
    docker: &Docker,
    container: &SessionContainer,
) {
    let json = docker
        .inspect(&container.name, "{{json .Config.Env}}")
        .expect("the running container answers for its environment");
    let environment: Vec<String> =
        serde_json::from_str(&json).expect("the environment is a JSON array of strings");
    let mut named = environment
        .iter()
        .filter(|variable| variable.split('=').next() == Some(GIT_CONFIG_ENV));
    let author = named
        .next()
        .expect("the launch does not name the commit author's file");
    assert!(
        named.next().is_none(),
        "the launch names the commit author's file more than once: {environment:?}"
    );
    assert_eq!(
        author,
        &format!(
            "{GIT_CONFIG_ENV}={}",
            container.home.join(GIT_CONFIG_FILE).display()
        ),
        "the launch does not name the file this build writes"
    );
    for variable in &environment {
        let name = variable.split('=').next().unwrap_or_default();
        assert!(
            !name.starts_with("GIT_AUTHOR_") && !name.starts_with("GIT_COMMITTER_"),
            "the launch carries an author of its own, so the commit below does not measure the file: {variable}"
        );
        assert_ne!(
            name, "GIT_CONFIG_SYSTEM",
            "the launch redirects the system config at a file of its own: {variable}"
        );
    }
}

/// `docker exec s_<id> sh -c <script>`, answering its stdout.
fn exec(container: &str, script: &str) -> String {
    let output = Command::new("docker")
        .args(["exec", container, "sh", "-c", script])
        .output()
        .expect("docker exec runs");
    assert!(
        output.status.success(),
        "docker exec failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

#[test]
fn a_second_start_never_fails_on_a_leftover_name() {
    // Spec item 6's first line, and the reason it exists: `--rm` covers a container that *stopped*, and
    // nothing covers one this process lost track of — a `kill -9`, a crash, a row removed while its
    // container lived. So a start removes any container of its name
    // first, and asking twice is boring.
    if !ready() {
        return;
    }
    let runtime = runtime();
    let scratch = Scratch::new("start", ID_START);
    scratch.project();
    let settings = settings(&scratch.path);
    let helper = stand_in_helper(&scratch.path);
    let backend = DockerBackend::for_test(settings.clone()).with_helper(&helper);
    let docker = settings.docker();
    let session = session(ID_START);
    let container = SessionContainer::of_named(&settings, &session, &helper)
        .expect("a project with no recipe runs the base image");
    rm_container(&container.name);
    docker.remove_network(&container.network);

    start(&runtime, &backend, &session);
    let first = docker
        .inspect(&container.name, "{{.Id}}")
        .expect("the first container");
    assert_eq!(
        docker
            .inspect(&container.name, "{{.State.Status}}")
            .expect("the container answers for its status"),
        "running"
    );

    // Stop it: `--rm` makes the daemon remove it — but not before `docker stop` returns. Measured here: the
    // removal is the daemon's own work after the process has exited, so it lands a moment later. That window
    // is exactly why the spec asks for `rm -f` before every start rather than trusting the flag.
    runtime.block_on(async {
        backend.stop(&session).await.expect("a stop works");
    });
    assert!(
        wait_gone(&docker, &container.name),
        "`--rm` left the container behind for two seconds"
    );

    // …and a start after that — the "leftover" case the spec's `rm -f` is for — succeeds.
    start(&runtime, &backend, &session);
    let second = docker
        .inspect(&container.name, "{{.Id}}")
        .expect("the second container");
    assert_ne!(first, second, "the second start reused the first container");
    assert_eq!(
        docker
            .inspect(&container.name, "{{.State.Status}}")
            .expect("the container answers for its status"),
        "running"
    );

    // The leftover this story is really about: a container this process cannot stop, because it does not
    // know it is there. Plant one under the name and start anyway — after waiting out the `--rm` removal the
    // stop above started, or the plant itself races it (the review of this story caught the second stop
    // here with no wait, one line after the first one had one).
    runtime.block_on(async {
        backend.stop(&session).await.expect("a stop works");
    });
    assert!(
        wait_gone(&docker, &container.name),
        "the stop before the plant left the container behind for two seconds"
    );
    // A container this process cannot stop, because it does not know it is there: the run vector with
    // `--detach` and a command that stays alive, which is what a leftover from a crashed server looks like.
    let mut planted = container.run_args(false);
    planted.remove(
        planted
            .iter()
            .position(|a| a == "-i")
            .expect("-i is in the vector"),
    );
    planted.insert(1, "--detach".to_string());
    let image_at = planted
        .iter()
        .position(|argument| argument == &container.image)
        .expect("the vector names its image");
    planted.truncate(image_at + 1);
    planted.push("sleep".to_string());
    planted.push("30".to_string());
    let output = Command::new("docker")
        .args(&planted)
        .output()
        .expect("docker runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        docker
            .inspect(&container.name, "{{.Id}}")
            .expect("the container has an id"),
        String::from_utf8_lossy(&output.stdout).trim(),
        "the planted container is not the one under the name"
    );
    start(&runtime, &backend, &session);
    assert_ne!(
        docker
            .inspect(&container.name, "{{.Id}}")
            .expect("the container has an id"),
        String::from_utf8_lossy(&output.stdout).trim(),
        "the start did not replace the leftover container"
    );

    runtime.block_on(async {
        backend
            .delete(&session, &Retained::nothing())
            .await
            .expect("the teardown works");
    });
}

#[test]
fn removing_the_container_loses_nothing_the_worktree_holds() {
    // The acceptance's third line, and the one claim this system rests on: session data lives in host
    // directories, so a container is disposable. The probe is a commit the *container* makes — if the host's
    // branch still has it after a stop, a removal and a resume, the claim is a fact.
    if !ready() {
        return;
    }
    let runtime = runtime();
    let scratch = Scratch::new("resume", ID_RESUME);
    scratch.project();
    let settings = settings(&scratch.path);
    let helper = stand_in_helper(&scratch.path);
    let backend = DockerBackend::for_test(settings.clone()).with_helper(&helper);
    let docker = settings.docker();
    let session = session(ID_RESUME);
    let container = SessionContainer::of_named(&settings, &session, &helper)
        .expect("a project with no recipe runs the base image");
    rm_container(&container.name);
    docker.remove_network(&container.network);

    start(&runtime, &backend, &session);
    exec(
        &container.name,
        "cd /work && echo written-by-the-container > from-container.txt && \
         git add from-container.txt && \
         git -c user.email=verify@example -c user.name=verify commit --quiet -m from-container",
    );
    let head = exec(&container.name, &format!("git rev-parse agent/{ID_RESUME}"));

    // The container goes away entirely — stopped, then removed — and comes back.
    runtime.block_on(async {
        backend.stop(&session).await.expect("a stop works");
    });
    assert!(
        wait_gone(&docker, &container.name),
        "the stop left the container behind for two seconds"
    );
    assert!(
        docker.remove_container(&container.name) || !docker.container_exists(&container.name),
        "the removal is idempotent"
    );

    runtime.block_on(async {
        backend.resume(&session).await.expect("a resume works");
    });
    assert!(
        wait_running(&docker, &container.name),
        "the resume's container never came up"
    );
    assert_eq!(
        docker
            .inspect(&container.name, "{{.State.Status}}")
            .expect("the container answers for its status"),
        "running",
        "the resume did not start a container"
    );
    // The container the resume made finds the work: the commit, the branch, and the file.
    assert_eq!(
        exec(&container.name, &format!("git rev-parse agent/{ID_RESUME}")),
        head,
        "the branch moved when the container was replaced"
    );
    assert_eq!(
        exec(&container.name, "cat /work/from-container.txt"),
        "written-by-the-container"
    );
    assert!(
        scratch
            .path
            .join(".worktrees")
            .join(ID_RESUME)
            .join("from-container.txt")
            .is_file(),
        "the file the container wrote is not on the host"
    );

    runtime.block_on(async {
        backend
            .delete(&session, &Retained::nothing())
            .await
            .expect("the teardown works");
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_starts_of_one_session_do_not_race() {
    // Spec item 6's fourth line. Without the lock these eight starts interleave `rm -f` and `run` and some
    // fail with "the container name is already in use" — the failure is timing-dependent by nature, so the
    // assertion is the invariant that matters: every start succeeded and exactly one container is running.
    if !ready() {
        return;
    }
    let scratch = Scratch::new("race", ID_RACE);
    scratch.project();
    let settings = settings(&scratch.path);
    let helper = stand_in_helper(&scratch.path);
    let backend = DockerBackend::for_test(settings.clone()).with_helper(&helper);
    let docker = settings.docker();
    let container = SessionContainer::of_named(&settings, &session(ID_RACE), &helper)
        .expect("a project with no recipe runs the base image");
    rm_container(&container.name);
    docker.remove_network(&container.network);
    backend
        .provision(&session(ID_RACE), Step::Network, None)
        .await
        .expect("the network step works");

    // Each task gets its own **clone**, which is what production does (the provisioner consumes a cloned
    // `Backends`), so a lock that stopped being shared between clones would fail here.
    let mut handles = Vec::new();
    for _ in 0..8 {
        let backend = backend.clone();
        handles.push(tokio::spawn(async move {
            backend
                .provision(&session(ID_RACE), Step::Container, None)
                .await
        }));
    }
    let mut failures = Vec::new();
    for handle in handles {
        match handle.await.expect("the task does not panic") {
            Ok(_) => {}
            Err(error) => failures.push(error.to_string()),
        }
    }
    assert!(failures.is_empty(), "a start raced another: {failures:?}");
    assert!(
        wait_running(&docker, &container.name),
        "no container came up after eight concurrent starts"
    );
    assert_eq!(
        docker
            .inspect(&container.name, "{{.State.Status}}")
            .expect("the container answers for its status"),
        "running"
    );
    let running = Command::new("docker")
        .args([
            "ps",
            "--quiet",
            "--filter",
            &format!("name=^{}$", container.name),
        ])
        .output()
        .expect("docker ps runs");
    assert_eq!(
        String::from_utf8_lossy(&running.stdout).lines().count(),
        1,
        "more than one container answers to the session's name"
    );

    backend
        .delete(&session(ID_RACE), &Retained::nothing())
        .await
        .expect("the teardown works");
}

/// the egress proxy's place is a session network's, and a teardown has to take it off again.
///
/// What this measures is **this build's join and leave**, not the proxy's own behaviour (`src/egress.rs`
/// proves the rules and the bytes without a daemon, and the gate's `case_egress_proxy` proves the wire).
///
/// The stand-in is `sleep infinity` in the same image, under the name the teardown **detaches**: the two
/// detaches `remove_network` makes are by container name (`hs_key`, `hs_egress`), so a proxy under any other
/// name cannot be taken off and `docker network rm` then refuses the network — which is exactly the assertion
/// below, and a stand-in called something else made it unprovable (measured that: the test skipped
/// whenever a proxy *was* running and failed whenever one was not, so its real path never ran). The name is
/// only safe because of the SKIP: with a live proxy on the machine this test does not run at all — and
/// because the stand-in holds itself away in a guard, so a failing assertion cannot leave `hs_egress` behind
/// and turn every later run's SKIP into a pass.
///
/// The last assertion is the load-bearing one: `docker network rm` **refuses** a network that still has an
/// endpoint on it, so a teardown that forgot the detach would leave the network behind with a `warn` — and a
/// `deleting` row is what ADR-0023 says a delete must never leave. It drives `SessionBackend::undo`, not
/// `Docker`, so the assertion is about the backend's order and not about the helper it calls.
#[test]
fn the_egress_proxy_joins_a_session_network_under_its_alias_and_leaves_it() {
    if !ready() {
        return;
    }
    let docker = Docker::new(None);
    if docker.running(PROXY_NAME) {
        eprintln!(
            "SKIP tests/container.rs: an egress proxy is running on this machine, and this test must not \
             replace it"
        );
        return;
    }
    let stand_in = PROXY_NAME;
    // Held **before** the first assertion, so a panic anywhere below cannot leave a container whose name the
    // SKIP above reads.
    let _stand_in = StandIn {
        docker: &docker,
        name: stand_in,
    };
    let network = network_name("", ID_PROXY);
    docker.remove_container(stand_in);
    let _ = docker.remove_network(&network);
    docker
        .create_internal_network(&network)
        .expect("the session network is creatable");

    let started = Command::new("docker")
        .args([
            "run",
            "--detach",
            "--name",
            stand_in,
            "--network",
            holosmith::docker::EGRESS_NETWORK,
            &image(),
            "sleep",
            "infinity",
        ])
        .output()
        .expect("docker runs");
    assert!(
        started.status.success(),
        "the stand-in proxy did not start: {}",
        String::from_utf8_lossy(&started.stderr)
    );
    assert!(
        wait_running(&docker, stand_in),
        "the stand-in proxy never came up"
    );

    docker
        .join_network(&network, stand_in, PROXY_ALIAS)
        .expect("the proxy joins the session network");
    // The **alias**, not the name: `egress-proxy` is what a session's container resolves, and Docker's DNS
    // answers it only because the join named it.
    let aliases = docker
        .inspect(
            stand_in,
            &format!("{{{{(index .NetworkSettings.Networks \"{network}\").Aliases}}}}"),
        )
        .unwrap_or_else(|error| panic!("the proxy's networks cannot be read: {error}"));
    assert!(
        aliases.contains(PROXY_ALIAS),
        "the session network knows the proxy by {PROXY_ALIAS}: {aliases}"
    );

    // A network with a live endpoint on it does not come off, which is why the teardown leaves first.
    assert!(
        !docker.remove_network(&network),
        "a network whose endpoint is still attached must not be removable"
    );
    // And the backend's own teardown is the thing that leaves before it removes: `undo` of the network step,
    // which is what the provisioner calls when a later step fails and what a delete runs.
    let scratch = Scratch::new("proxy", ID_PROXY);
    let backend = DockerBackend::for_test(settings(&scratch.path));
    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    runtime
        .block_on(backend.undo(&session(ID_PROXY), Step::Network))
        .expect("the network step can be undone");
    assert!(
        !docker.succeeds(&["network", "inspect", &network]),
        "the network is gone after the backend's own teardown"
    );
}

/// A container that takes itself away when the test ends — including when an assertion between its start and
/// the end panics.
///
/// The stand-in wears the machine's own proxy name, so a panic that left it running would make the next run's
/// `running(PROXY_NAME)` SKIP answer *pass* on the very test that failed: the failure mode the baseline
/// found, reached by the other door.
struct StandIn<'a> {
    docker: &'a Docker,
    name: &'a str,
}

impl Drop for StandIn<'_> {
    fn drop(&mut self) {
        self.docker.remove_container(self.name);
    }
}

/// The launch, measured as the container sees it: the helper is the main process, pi runs on the terminal it owns,
/// the terminal's bytes are a stream, and the exit is pi's own.
///
/// **The container's `pi` is a script this test writes**, bound over the image's `/usr/local/bin/pi` the way V1 binds a
/// probe over the command: the image's own pi is a TUI that would have to be typed at, and what this case is about is
/// the launch and the exit, which need a program whose ending the test decides. The helper is the **real** artifact —
/// `dist/<triple>/holosmith`, static — because the mount a session makes is a bind of the running binary, and a test
/// process's own `current_exe` is the *test* binary, not the product.
///
/// The two arms are `crate::exit`'s two rows whose subject this change preserves: a program that quits cleanly is
/// `pi_exit` (the row `stopped`), and one a signal killed is `error` with a reason made of the code and what it drew.
/// The row itself is the transition table's (`sessions/state.rs`, unit-tested); what only a container can say is what
/// the classifier is handed.
#[test]
fn the_helper_is_the_main_process_and_pi_quits_or_is_killed_inside_it() {
    if !ready() {
        return;
    }
    let Some(helper) = static_helper() else {
        eprintln!(
            "SKIP the_helper_is_the_main_process_and_pi_quits_or_is_killed_inside_it: no static artifact \
             (run `scripts/build.sh`, or set HOLOSMITH_TEST_HELPER): a container cannot run this host's dynamically \
             linked debug build, and the helper a session mounts is the release's own file"
        );
        return;
    };
    for (id, script, clean) in [
        // Quits by itself, after drawing a screen the way a full-screen program does.
        (
            ID_LAUNCH,
            "printf '\\033[2J\\033[Hthe terminal drew this\\r\\n'\nexit 0\n",
            true,
        ),
        // Killed, after drawing the same: a program a signal ended is `128 + signo`, and its drawn line is the
        // reason's material.
        (
            ID_KILLED,
            "printf '\\033[2Hthe terminal drew this\\r\\n'\nkill -9 $$\n",
            false,
        ),
    ] {
        let scratch = Scratch::new(&format!("launch-{id}"), id);
        let worktree = scratch.project();
        let mut container = container(&scratch.path, id);
        let mounts = container.mounts.clone();
        std::fs::create_dir_all(&mounts.agent.host).expect("the agent directory is creatable");

        // The static artifact as the sixth mount, at its own path.
        container.mounts.helper = Mount {
            host: helper.clone(),
            at: helper.clone(),
            read_only: true,
            source: Source::File,
        };
        // Checked **after** the override: a check of the pre-override value would be a check of the *test harness*
        // (a test process's `current_exe` is not the product), and it would pass while the vector below ran a file that
        // is not there.
        container
            .mounts
            .check()
            .expect("the mounts with the real helper are all on disk");

        // The script stands in for pi: one file, bound read-only where the image's own pi is.
        let bin = scratch.path.join("bin");
        std::fs::create_dir_all(&bin).expect("the scratch bin directory is creatable");
        let pi = bin.join("pi");
        std::fs::write(&pi, format!("#!/bin/sh\n{script}")).expect("the fake pi is writable");
        std::fs::set_permissions(&pi, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .expect("the fake pi is executable");

        let docker = Docker::new(None);
        docker
            .create_internal_network(&container.network)
            .expect("the session network is creatable");
        rm_container(&container.name);

        // The production vector, with one more read-only bind just before the image — which is where a `-v` belongs
        // — and the command exactly as a session runs it.
        // The image's own answer, the one the backend asks before it launches: this test image may or may not carry
        // the delegation extension, and the vector follows the answer rather than a copy of it (ADR-0155).
        let subagents = holosmith::agent::subagents_in(&docker, &container.image);
        let mut arguments: Vec<String> = container.run_args(subagents);
        let image = arguments
            .iter()
            .position(|argument| argument == &container.image)
            .expect("the run vector names its image");
        arguments.splice(
            image..image,
            [
                "-v".to_string(),
                format!("{}:/usr/local/bin/pi:ro", pi.display()),
            ],
        );
        // The image has moved two places along (one `-v` and its value), so the command is found from where it is now
        // rather than from where it was before the splice.
        let image = arguments
            .iter()
            .position(|argument| argument == &container.image)
            .expect("the vector still names its image");
        let launch = &arguments[image + 1..];
        let helper_path = helper.display().to_string();
        let mut expected = vec![
            helper_path.as_str(),
            "pty",
            "--protocol",
            "1",
            "--",
            "pi",
            "--approve",
        ];
        // The extension's two words are the image's, so the expectation is composed from the same answer the vector
        // was: a test image without the package must keep this assertion, not fail it.
        if subagents {
            expected.extend(["-e", holosmith::agent::SUBAGENTS]);
        }
        expected.extend(["--model", "claude-sonnet-4.5", "--thinking", "high"]);
        assert_eq!(
            launch, expected,
            "the container's command is the helper and pi after it"
        );

        let mut child = Command::new("docker")
            .args(&arguments)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("docker runs");
        // The terminal's stdin stays **open** for the whole run: a `docker run -i` whose stdin closes is the helper's
        // EOF, which hangs the program up and would turn a clean exit into the escalation's 129.
        let held = child.stdin.take();
        let output = child.wait_with_output().expect("the container ends");
        drop(held);
        rm_container(&container.name);
        let terminal = String::from_utf8_lossy(&output.stdout).into_owned();
        let errors = String::from_utf8_lossy(&output.stderr).into_owned();

        // The stream is a terminal's: the drawing arrives, and its escape sequences arrive with it.
        assert!(
            terminal.contains("the terminal drew this"),
            "the terminal's bytes did not reach the server: {terminal:?} ({errors})"
        );
        assert!(
            terminal.contains('\u{1b}'),
            "the stream carried no escape sequence, so it is not a terminal's: {terminal:?}"
        );
        assert!(
            worktree.is_dir(),
            "the worktree is the container's, and it is still on the host"
        );

        let code = output
            .status
            .code()
            .expect("docker run reports the container's status");
        match holosmith::exit::classify(false, code, &terminal, &errors) {
            holosmith::exit::Exit::Clean => {
                assert!(clean, "a killed pi classified as a clean exit: {code}");
                // Exit 0 without a stop of ours is `pi_exit`, and that is the row the session ends in.
                assert_eq!(code, 0, "a clean exit is code 0: {terminal:?}");
            }
            holosmith::exit::Exit::Failed { reason } => {
                assert!(!clean, "a clean exit classified as a failure: {code}");
                assert_eq!(code, 137, "a killed pi is 128 + 9: {terminal:?}");
                assert!(
                    reason.starts_with("the container exited 137: "),
                    "the reason does not begin with the code: {reason}"
                );
                assert!(
                    reason.contains("the terminal drew this"),
                    "the reason does not carry what the terminal last drew: {reason}"
                );
                assert!(
                    !reason.contains('\u{1b}'),
                    "the reason carries an escape sequence rather than text: {reason:?}"
                );
            }
            holosmith::exit::Exit::Expected => {
                panic!("the test asked for no stop, so this exit is nobody's but the program's")
            }
        }
    }
}
