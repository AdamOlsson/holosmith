//! A real session, end to end: the helper launched in a container, pi drawing on the terminal it owns, and the launch
//! and the stream written down in `session.log` — plus the agent step's failure path.
//!
//! **A session's helper is the release's own static file**, and a test process's `current_exe` is the test harness, so
//! a test that launches one has to name it: `HOLOSMITH_TEST_HELPER`, or `dist/<triple>/holosmith` as
//! `scripts/build.sh` writes it. Without one the launch test prints one `SKIP` and returns, because there is nothing a
//! container can run — the debug build is dynamically linked against this host's glibc, and a Debian-based image
//! answers `weak version 'GLIBC_2.39' not found`. `DockerBackend::with_helper` is that seam, and production never
//! uses it.
//!
//! Everything here needs a daemon **and** an image, so every test returns early when there is neither — a
//! machine without Docker is a supported machine (a hub), and the gate's Docker cases guard the same way.
//! `HOLOSMITH_TEST_IMAGE` names another image; `HOLOSMITH_KEEP_SCRATCH=1` keeps the scratch root.
//!
//! **The scratch root is under `target/`**, because the daemon resolves a bind mount's source in the host's
//! mount namespace and this sandbox's `/tmp` is a tmpfs it cannot see (ADR-0035). Since that applies
//! to the **data root** as well: `<data>/sessions/<id>/pi-home` is mounted into the container, so a data root
//! the daemon cannot see would give pi an empty directory and no error at all.

use std::path::{Path, PathBuf};
use std::process::Command;

use holosmith::backend::{BackendError, DockerBackend, ProcessEnd, SessionBackend, Step};
use holosmith::config::LinearMcp;
use holosmith::container::{ContainerSettings, Limits};
use holosmith::sessions::{Session, Status};
use holosmith::worktree::Retained;

/// One id per test: a container is `s_<id>` and a network is `agents_<id>`, and these two run in parallel.
const ID: &str = "0a1b2c3d4e5f6a7b";
const ID_VERSION: &str = "0a1b2c3d4e5f6a7c";

/// A scratch repository, data root and worktree under the workspace's `target/`.
struct Scratch {
    path: PathBuf,
}

impl Scratch {
    fn new(label: &str) -> Self {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .canonicalize()
            .expect("the workspace root resolves");
        let path = workspace
            .join("target")
            .join(format!("agent-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the scratch directory is creatable");
        Self { path }
    }

    fn repository(&self) -> PathBuf {
        self.path.join("projects").join("holosmith")
    }

    /// A project repository with one commit and a session worktree on `agent/<ID>`.
    ///
    /// The working tree also gets a project-local prompt (`.pi/prompts/probe.md`), which **was** the observable project
    /// trust had: pi loads project `.pi` resources only for a trusted project, and `get_commands` listed them. Nothing
    /// asks pi that any more — a session has no command channel — so the flag's *effect* is unmeasured until typing
    /// reaches the terminal; what is measured is that `--approve` is on the launch line (ADR-0137). The file stays
    /// because a session's worktree is what a session has, and the prompt is one of the things in it.
    fn project(&self, id: &str) -> PathBuf {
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
            let output = Command::new("git")
                .args(&arguments)
                .current_dir(&repository)
                .output()
                .expect("git runs");
            assert!(
                output.status.success(),
                "git {arguments:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let worktree =
            holosmith::worktree::Worktree::of(&self.path.join("projects"), "holosmith", id);
        let output = Command::new("git")
            .args([
                "worktree",
                "add",
                "-b",
                &worktree.branch,
                &worktree.path.to_string_lossy(),
                "HEAD",
            ])
            .current_dir(&repository)
            .output()
            .expect("git runs");
        assert!(
            output.status.success(),
            "git worktree add failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        std::fs::create_dir_all(worktree.path.join(".pi/prompts"))
            .expect("the worktree is writable");
        std::fs::write(
            worktree.path.join(".pi/prompts/probe.md"),
            "---\ndescription: a project-local prompt\n---\nprobe body\n",
        )
        .expect("the worktree is writable");
        worktree.path
    }

    fn settings(&self, image: &str) -> ContainerSettings {
        ContainerSettings {
            projects_root: self.path.join("projects"),
            data_root: self.path.join("data"),
            image: image.to_string(),
            docker_host: None,
            limits: Limits::default(),
            container_prefix: String::new(),
            network_prefix: String::new(),
            mcp: LinearMcp::Off,
            agent_config: holosmith::config::Agent::default(),
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if std::env::var_os("HOLOSMITH_KEEP_SCRATCH").is_none() {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

fn image() -> String {
    std::env::var("HOLOSMITH_TEST_IMAGE").unwrap_or_else(|_| "pi-agent:local".to_string())
}

/// Whether this machine can run a container of the image, and therefore whether the test means anything.
fn ready(image: &str) -> bool {
    Command::new("docker")
        .args(["image", "inspect", image])
        .output()
        .is_ok_and(|output| output.status.success())
}

/// The static artifact a container can run: `HOLOSMITH_TEST_HELPER`, or `dist/<triple>/holosmith`.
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

/// Run the network, container and pi steps, and answer nothing: each one's `Ok` is the fact.
async fn provision(backend: &DockerBackend, session: &Session) {
    for step in [Step::Network, Step::Container, Step::Pi] {
        backend
            .provision(session, step, None)
            .await
            .unwrap_or_else(|error| panic!("the {step} step works: {error:?}"));
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .expect("a runtime is buildable")
}

/// The story's demo, as a test: a real session's container runs the helper, pi draws on the terminal it owns, and the
/// launch and the stream are both facts of the session — the launch line in its log, the screen in the exit's report.
///
/// Measured on this host with `pi-agent:local`: pi's screen is about five kilobytes of a full-screen interface — a
/// cursor-addressed box, `ESC[?1049h` first — so the fact asserted is an escape sequence below a launch line, not a
/// banner whose wording a pi release could change.
///
/// **The row reaching `idle` is the provisioner's** and is asserted where it is written (the transition table's own
/// tests); what this measures is the step that produces it — the pi step answers `Ok` only when the terminal drew —
/// plus the two places the session's own facts are kept.
#[test]
fn a_real_session_runs_the_helper_and_pi_draws_in_the_session_log() {
    let image = image();
    if !ready(&image) {
        println!(
            "SKIP a_real_session_runs_the_helper_and_pi_draws_in_the_session_log: no image {image}"
        );
        return;
    }
    let Some(helper) = static_helper() else {
        println!(
            "SKIP a_real_session_runs_the_helper_and_pi_draws_in_the_session_log: no static artifact (run \
             `scripts/build.sh`, or set HOLOSMITH_TEST_HELPER): a container cannot run this host's dynamically linked \
             debug build, and a session's helper is the release's own file"
        );
        return;
    };
    let scratch = Scratch::new("launch");
    scratch.project(ID);
    let settings = scratch.settings(&image);
    let backend = DockerBackend::for_test(settings.clone()).with_helper(&helper);
    let session = session(ID);
    let runtime = runtime();

    // The three steps, of which the last is readiness: `first_bytes` answers `Ok` only once the terminal has drawn.
    runtime.block_on(provision(&backend, &session));

    // The log's first line is the launch line, written before the process starts.
    let log = std::fs::read_to_string(
        scratch
            .path
            .join("data/sessions")
            .join(ID)
            .join(holosmith::exit::LOG_FILE),
    )
    .expect("the session log exists");
    let launch = log.lines().next().unwrap_or_default();
    assert!(
        launch.starts_with("launched ") && launch.contains(&image),
        "the log's first line is not the launch line: {launch}"
    );
    // The extension's two words are the image's answer, so this asks the same question the backend asked and holds the
    // line to it: a test image without the package (`pi-agent:local` is one) gets the fixed words and the line says so,
    // and an image that carries it gets `-e` and the line says that. What may not happen is a line that disagrees with
    // the argv, because the launch line is the one place an operator reads which of the two a session got (ADR-0155).
    let subagents = holosmith::agent::subagents_in(&holosmith::docker::Docker::new(None), &image);
    let mut wanted = vec!["pty", "--protocol", "1", "--", "pi", "--approve"];
    if subagents {
        wanted.extend(["-e", holosmith::agent::SUBAGENTS]);
    }
    wanted.extend(["--model", "claude-sonnet-4.5", "--thinking", "high"]);
    let wanted = wanted.join(" ");
    assert!(
        launch.contains(&wanted),
        "the launch line does not name the helper's protocol, pi's own flags and the image's delegation extension: \
         {launch}"
    );
    let delegation = if subagents {
        "subagents present"
    } else {
        "subagents absent"
    };
    assert!(
        launch.contains(delegation),
        "the launch line does not say whether the image carries the delegation extension: {launch}"
    );

    // …and pi's own bytes are on the stream. The reader keeps the terminal's tail from the moment the helper starts,
    // so the report an exit carries has what pi drew before anything stopped it — and that tail is what
    // `Exits::record` appends to the log above (the append is `tests/exit.rs`'s).
    //
    // **The session is stopped rather than waited on**: in this shape pi stays on its terminal (measured — it drew its
    // screen and kept running), so "the agent exits by itself" is not a fact this test can lean on. The report is
    // buffered until somebody takes it, which is why the watcher is taken after the stop and still answers.
    let end = runtime.block_on(async {
        backend.stop(&session).await.expect("a stop works");
        let watcher = backend
            .supervise(&session)
            .await
            .expect("the launch left a process to supervise");
        tokio::time::timeout(std::time::Duration::from_secs(120), watcher.wait())
            .await
            .expect("the stopped container's exit is reported within two minutes")
    });
    let ProcessEnd::Exited {
        code,
        terminal,
        errors,
    } = end
    else {
        panic!("the launch was no longer current, so nothing was reported: {end:?}");
    };
    assert!(
        terminal.contains('\u{1b}'),
        "the stream carried no escape sequence, so pi never drew: {terminal:?} ({errors})"
    );
    assert_ne!(
        code, -1,
        "the process could not be waited on, so the code is nobody's: {terminal:?} ({errors})"
    );

    runtime
        .block_on(backend.delete(&session, &Retained::nothing()))
        .expect("the teardown works");
}

/// The version assertion's failure path: an image whose pi cannot answer fails the session at the container
/// step, with a sentence that names the image. (A *mismatched* version is the same path with a different
/// sentence — `agent::version_sentence`'s unit test pins the wording, because producing a second image with a
/// different pi is not something a test on this machine can do.)
#[test]
fn an_image_whose_pi_cannot_answer_fails_the_session_at_the_container_step() {
    let image = image();
    if !ready(&image) {
        println!("SKIP an_image_whose_pi_cannot_answer...: no image {image}");
        return;
    }
    let scratch = Scratch::new("version");
    scratch.project(ID_VERSION);
    let settings = scratch.settings("holosmith-no-such-image:local");
    let backend = DockerBackend::for_test(settings.clone());
    let session = session(ID_VERSION);
    let runtime = runtime();

    runtime.block_on(async {
        backend
            .provision(&session, Step::Network, None)
            .await
            .expect("the network step does not need the image");
        let error = backend
            .provision(&session, Step::Container, None)
            .await
            .expect_err("an image that cannot answer is a failed session");
        let BackendError::Failed { reason, .. } = error else {
            panic!("the failure is not a reason: {error:?}");
        };
        assert!(
            reason.contains("holosmith-no-such-image:local"),
            "the sentence does not name the image: {reason}"
        );
        assert!(
            reason.contains("which pi it runs"),
            "the sentence does not say what could not be answered: {reason}"
        );
        backend
            .delete(&session, &Retained::nothing())
            .await
            .expect("the teardown works");
    });
}
