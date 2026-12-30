//! Delete: `DELETE /api/sessions/{id}` answers 202 with the row now `deleting`, and the removal — the session's
//! record into the archive, the backend's resources, the key and the row — happens off the request's task.
//!
//! **A delete is never refused.** There is no snapshot to fail and no query to force: a worktree that is not
//! there, a worktree holding uncommitted work, a branch with commits no target has and a repository git cannot
//! read are all things the removal meets after the 202, and each one of them ends with the row gone. What the
//! operator gets is the sheet's two dialogs before the request, and the record under `<data>/archive` after it.
//!
//! Two states a delete meets are produced the way the server produces them — `idle` by letting a fast
//! stub provision, `starting` by a create — and two are driven by hand: `running` (nothing in the API
//! stops or settles a turn the test wants held open) and `deleting` (the stub's removal is instant,
//! so the only way to see a row that a *failed* removal left behind is to put it there). Both use the
//! table's own function, as the forced rung and the stop do.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::http::Method;
use holosmith_controller::backend::{Backends, Call, Provisioned, SessionBackend, Step};
use holosmith_controller::config::Config;
use holosmith_controller::container::ContainerSettings;
use holosmith_controller::http::error::{BAD_CLIENT, NOT_FOUND};
use holosmith_controller::http::{self, AppState, Guards, RouteKind};
use holosmith_controller::runtime::Backend;
use holosmith_controller::session_host::provisioner::Provisioner;
use holosmith_controller::state::sessions::state::{Transitioner, Trigger};
use holosmith_controller::state::sessions::{NewSession, Session, Status};
use serde_json::Value;

mod support;
use support::{
    PATIENCE, Response, Served, TempDir, fast_stub, request, state, state_in, with_stub,
};

/// The drain deadline a test gives `serve`, so a socket it forgot to drop cannot hold the server.
const GRACE: Duration = Duration::from_millis(100);

const ORIGIN: &str = "http://localhost:8080";

const BODY: &str = r#"{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}"#;

async fn post_create(addr: SocketAddr, key: &str) -> Response {
    let text = format!(
        "POST /api/sessions HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {ORIGIN}\r\n\
         Content-Type: application/json\r\nX-Holosmith-Client: 1\r\nIdempotency-Key: {key}\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{BODY}",
        BODY.len()
    );
    request(addr, &text).await
}

/// One delete, with the two headers every mutating request carries — `bad_client` reads the content type as
/// well, and a bodyless request is not exempt. A delete has no query: there is nothing a caller can say about
/// it beyond "this one".
async fn delete(addr: SocketAddr, id: &str) -> Response {
    let text = format!(
        "DELETE /api/sessions/{id} HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {ORIGIN}\r\n\
         Content-Type: application/json\r\nX-Holosmith-Client: 1\r\nContent-Length: 0\r\n\
         Connection: close\r\n\r\n"
    );
    request(addr, &text).await
}

fn created_id(response: &Response) -> String {
    assert_eq!(response.status, 202, "{}", response.body);
    let body: Value = serde_json::from_str(&response.body).expect("a create answers JSON");
    body["id"]
        .as_str()
        .expect("the response names an id")
        .to_string()
}

/// The ADR-0008 envelope for `code`: status, `content-type` and code, all asserted, because a test
/// that checks only the status is how a wrong code ships.
fn assert_envelope(response: &Response, status: u16, code: &str) {
    assert_eq!(response.status, status, "{}", response.body);
    assert_eq!(
        response.header("content-type"),
        Some("application/json"),
        "{}",
        response.body
    );
    let body: Value = serde_json::from_str(&response.body).expect("an envelope is JSON");
    assert_eq!(body["code"], code, "{}", response.body);
}

/// The 202 a delete answers with: the row, and the state the request is about to leave.
fn assert_deleting(response: &Response, id: &str) {
    assert_eq!(response.status, 202, "{}", response.body);
    assert_eq!(
        response.header("content-type"),
        Some("application/json"),
        "{}",
        response.body
    );
    let body: Value = serde_json::from_str(&response.body).expect("the answer is JSON");
    assert_eq!(body["id"], id, "{}", response.body);
    assert_eq!(body["status"], "deleting", "{}", response.body);
}

/// The default config with its data root inside the test's own directory: a delete archives the session's record
/// under it, and a test must not write into the machine's own data root.
fn config(dir: &TempDir) -> Config {
    Config {
        data_root: dir.file("data"),
        ..Config::default()
    }
}

fn row(state: &AppState, id: &str) -> Option<Session> {
    let database = state.database.lock().expect("the lock is not poisoned");
    database.sessions().get(id).expect("the row reads")
}

async fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + PATIENCE;
    while !condition() {
        assert!(
            std::time::Instant::now() < deadline,
            "{what} did not happen within {PATIENCE:?}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn wait_status(state: &AppState, id: &str, want: Status) {
    wait_until("the session reached the expected state", || {
        row(state, id).map(|session| session.status) == Some(want)
    })
    .await;
}

async fn wait_gone(state: &AppState, id: &str) {
    wait_until("the session's row was removed", || row(state, id).is_none()).await;
}

/// How many committed events the session's log holds.
fn log_len(state: &AppState, id: &str) -> usize {
    let database = state.database.lock().expect("the lock is not poisoned");
    database
        .events()
        .read_since(id, 0, 500)
        .expect("the log reads")
        .len()
}

/// One state change through the one state function, as the policies that will move a session will.
async fn drive(state: &AppState, id: &str, trigger: Trigger, reason: Option<&str>) {
    Transitioner::new(Arc::clone(&state.database), state.events.clone())
        .apply(id, trigger, reason)
        .await
        .expect("the move is in the table");
}

/// The calls a delete makes, without the provisioning ones a create's task ran first.
fn lifecycle(stub: &holosmith_controller::backend::StubBackend) -> Vec<Call> {
    stub.calls()
        .into_iter()
        .filter(|call| !matches!(call, Call::Provision(_) | Call::Undo(_)))
        .collect()
}

#[tokio::test]
async fn a_delete_answers_the_deleting_row_and_then_removes_it() {
    let dir = TempDir::new("delete-round-trip");
    let stub = fast_stub();
    let state = with_stub(state_in(&dir, config(&dir)), stub.clone());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "delete-round-trip").await);
    wait_status(&state, &id, Status::Idle).await;
    // The row can be ahead of its events (the writer commits on its own tick), so the log is waited
    // for rather than sampled: the count the removal has to take is the count that exists.
    wait_until("the provisioning's events are committed", || {
        log_len(&state, &id) > 0
    })
    .await;
    let before = log_len(&state, &id);
    assert!(
        before > 0,
        "the log was empty before the delete, so nothing would prove it was removed"
    );

    let accepted = delete(served.addr, &id).await;
    assert_deleting(&accepted, &id);

    // The removal is a task's, so the row is the thing to wait for — never the answer.
    wait_gone(&state, &id).await;

    // The log goes with the row (ADR-0023): a removed session's transcript is not left behind as
    // rows nothing can read.
    assert_eq!(
        log_len(&state, &id),
        0,
        "{before} events of a removed session survived it"
    );

    // Nothing a client can read names the session any more: one row, the list, and its stream.
    let one = support::fetch(served.addr, &format!("/api/sessions/{id}")).await;
    assert_envelope(&one, 404, NOT_FOUND);
    let list = support::fetch(served.addr, "/api/sessions").await;
    assert_eq!(list.status, 200, "{}", list.body);
    assert!(
        !list.body.contains(&id),
        "the removed session is still listed: {}",
        list.body
    );

    // The backend was asked to remove what it owns, and nothing was asked of it before that: the delete has no
    // pre-check to fail.
    assert_eq!(lifecycle(&stub), [Call::Delete]);

    // The 202 is the row and nothing else: what a delete keeps is the archive, which is not part of an answer.
    let body: Value = serde_json::from_str(&accepted.body).expect("the answer is JSON");
    assert!(
        body.get("kept").is_none(),
        "the 202 still carries a keep-rule's answer: {}",
        accepted.body
    );
}

/// A row with a real worktree in a real repository on `main`, and the broker-backed backend over it with **no daemon**: the
/// worktree teardown is host git, and a container or a network the daemon has forgotten is a fact rather than a
/// failure (ADR-0023). Answers the state, the repository, the row's id and its worktree.
async fn docker_session(
    dir: &TempDir,
    key: &str,
) -> (AppState, std::path::PathBuf, String, std::path::PathBuf) {
    docker_session_on(dir, key, "main").await
}

/// The same session on a repository whose default branch is `branch`: a test about which mainline target the
/// repository has must say so rather than inherit the machine's `init.defaultBranch`.
async fn docker_session_on(
    dir: &TempDir,
    key: &str,
    branch: &str,
) -> (AppState, std::path::PathBuf, String, std::path::PathBuf) {
    let root = dir.file("projects");
    let repo = root.join("holosmith");
    support::repository_on(&repo, branch);
    let config = Config {
        projects_root: root.clone(),
        data_root: dir.file("data"),
        max_live_sessions: 2,
        ..Config::default()
    };
    let mut state = state_in(dir, config);
    state.backend = Backends::for_run(
        Backend::Docker,
        ContainerSettings::at(&root, dir.file("data")),
        state.recording.clone(),
    );
    let id = {
        let database = state.database.lock().expect("the lock is not poisoned");
        database
            .sessions()
            .create(
                &NewSession {
                    project: "holosmith".to_string(),
                    model: "claude-sonnet-4.5".to_string(),
                    thinking: "high".to_string(),
                    network: false,
                    client_key: Some(key.to_string()),
                    base_commit: None,
                },
                holosmith_controller::clock::unix_now(),
            )
            .expect("a session is creatable")
            .id
    };
    let session = row(&state, &id).expect("the row is there");
    let path = match state
        .backend
        .provision(&session, Step::Worktree, None)
        .await
        .expect("the worktree step works on a real repository")
    {
        Provisioned::Worktree {
            path, base_commit, ..
        } => {
            let database = state.database.lock().expect("the lock is not poisoned");
            database
                .sessions()
                .set_worktree(&id, &path, &base_commit)
                .expect("the row records the worktree");
            std::path::PathBuf::from(path)
        }
        Provisioned::Nothing => panic!("the worktree step recorded nothing"),
        Provisioned::DeviceNotice { .. } => {
            panic!("the worktree step recorded a device notice")
        }
    };
    (state, repo, id, path)
}

#[tokio::test]
async fn a_delete_takes_every_name_the_session_had() {
    // The delete's whole promise, measured at the repository: the worktree directory, its registration, the branch
    // with the agent's commit on it, and the WIP ref a previous release's snapshot left. What survives is the record
    // under the data root, and nothing in it can restore a worktree.
    let dir = TempDir::new("delete-takes-everything");
    let (state, repo, id, path) = docker_session(&dir, "delete-takes-everything").await;
    let served = Served::start(http::router(state.clone()), GRACE).await;
    std::fs::write(path.join("work.txt"), "committed\n").expect("the worktree is writable");
    support::git(&path, &["add", "work.txt"]);
    support::git(&path, &["commit", "--quiet", "-m", "the agent's commit"]);
    let reference = format!("refs/holosmith/wip/{id}");
    let head = support::git(&repo, &["rev-parse", &format!("agent/{id}")]);
    support::git(&repo, &["update-ref", &reference, &head]);
    // The sheet's second dialog counts these, and the number is what the delete destroys. `main` is still at the
    // base, so the commit is ahead and unmerged.
    let counted = support::fetch(served.addr, &format!("/api/sessions/{id}/commits")).await;
    assert_eq!(
        counted.body.trim(),
        r#"{"ahead":1,"unmerged":1}"#,
        "{}",
        counted.body
    );

    let accepted = delete(served.addr, &id).await;
    assert_deleting(&accepted, &id);
    wait_gone(&state, &id).await;

    assert!(!path.exists(), "the worktree outlived the delete");
    assert!(
        !support::branch_exists(&repo, &format!("agent/{id}")),
        "the branch outlived the delete"
    );
    assert_eq!(
        support::git(&repo, &["for-each-ref", &reference]),
        "",
        "the session's WIP ref outlived the delete"
    );
    // The record is the only thing left, and it is under the data root rather than the repository.
    let record = std::fs::read_dir(state.config.data_root.join("archive").join("holosmith"))
        .expect("the delete archived the session")
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect::<Vec<String>>();
    assert_eq!(
        record.len(),
        1,
        "the delete left no record, or more than one"
    );
    assert!(
        record[0].ends_with(&id),
        "the record is not named for the session: {record:?}"
    );

    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_delete_closes_the_sessions_stream() {
    let dir = TempDir::new("delete-closes-stream");
    let state = with_stub(state_in(&dir, config(&dir)), fast_stub());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "delete-closes-stream").await);
    wait_status(&state, &id, Status::Idle).await;

    let mut stream = support::Sse::connect(served.addr, &id, None).await;
    assert_eq!(stream.status, 200, "the stream did not open");

    let accepted = delete(served.addr, &id).await;
    assert_deleting(&accepted, &id);
    wait_gone(&state, &id).await;

    // `drain` reads until the server ends the response, and fails the test if it never does: that is
    // the whole assertion. Which frames arrive first is not: the `deleting` event is committed by the
    // writer on its own tick, and the removal does not wait for it.
    let frames = stream.drain(PATIENCE).await;
    assert!(
        frames.len() < 200,
        "the stream of a removed session forwarded {} frames",
        frames.len()
    );

    // A client that reconnects after the close is answered for a row that is gone.
    let again = support::Sse::connect(served.addr, &id, None).await;
    assert_eq!(again.status, 404, "a removed session still has a stream");
}

#[tokio::test]
async fn a_delete_removes_the_session_whose_worktree_holds_uncommitted_work() {
    // The delete this build removed a refusal for: a dirty worktree used to be a `409` when the snapshot could not
    // be taken, and now it is a session one DELETE removes. The backend is the Docker one over a real repository
    // with **no daemon** — the worktree teardown is host git, and a container or a network the daemon has
    // forgotten is a fact rather than a failure (ADR-0023).
    let dir = TempDir::new("delete-dirty-worktree");
    let (state, repo, id, path) = docker_session(&dir, "delete-dirty-worktree").await;
    let served = Served::start(http::router(state.clone()), GRACE).await;
    std::fs::write(path.join("work.txt"), "committed\n").expect("the worktree is writable");
    support::git(&path, &["add", "work.txt"]);
    support::git(&path, &["commit", "--quiet", "-m", "the agent's commit"]);
    std::fs::write(path.join("tracked.txt"), "uncommitted\n").expect("writable");

    let accepted = delete(served.addr, &id).await;
    assert_deleting(&accepted, &id);
    wait_gone(&state, &id).await;

    assert!(!path.exists(), "the worktree outlived the delete");
    assert!(
        !support::branch_exists(&repo, &format!("agent/{id}")),
        "the branch outlived the delete, and a delete keeps no work"
    );
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_repository_git_cannot_read_does_not_stop_the_delete() {
    // The fact the old refusal turned into an undeletable session: a row whose project is no longer a repository.
    // Git cannot take the worktree or the branch, so the removal logs that and the row goes anyway — nothing a
    // delete leaves behind is worse than a session nothing can remove.
    let dir = TempDir::new("delete-unreadable-repository");
    let root = dir.file("projects");
    let repo = root.join("holosmith");
    support::repository_on(&repo, "main");
    let config = Config {
        projects_root: root.clone(),
        data_root: dir.file("data"),
        max_live_sessions: 2,
        ..Config::default()
    };
    let mut state = state_in(&dir, config);
    state.backend = Backends::for_run(
        Backend::Docker,
        ContainerSettings::at(&root, dir.file("data")),
        state.recording.clone(),
    );
    let id = {
        let database = state.database.lock().expect("the lock is not poisoned");
        database
            .sessions()
            .create(
                &NewSession {
                    project: "holosmith".to_string(),
                    model: "claude-sonnet-4.5".to_string(),
                    thinking: "high".to_string(),
                    network: false,
                    client_key: Some("delete-unreadable".to_string()),
                    base_commit: None,
                },
                holosmith_controller::clock::unix_now(),
            )
            .expect("a session is creatable")
            .id
    };
    // A projects root whose project is a directory with no repository in it: `git -C` answers "not a git
    // repository" for every question the teardown asks.
    std::fs::remove_dir_all(repo.join(".git")).expect("the test made the repository");
    let served = Served::start(http::router(state.clone()), GRACE).await;

    let accepted = delete(served.addr, &id).await;
    assert_deleting(&accepted, &id);
    wait_gone(&state, &id).await;
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_session_with_no_worktree_is_removed_by_one_delete() {
    // A provision that failed before its worktree step, or a worktree an operator removed: the path holds nothing,
    // and a delete has nothing to ask about it. One DELETE removes the session.
    let dir = TempDir::new("delete-no-worktree");
    let stub = fast_stub();
    let state = with_stub(state_in(&dir, config(&dir)), stub.clone());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "delete-no-worktree").await);
    wait_status(&state, &id, Status::Idle).await;

    let accepted = delete(served.addr, &id).await;
    assert_deleting(&accepted, &id);
    wait_gone(&state, &id).await;

    assert_eq!(lifecycle(&stub), [Call::Delete]);
}

#[tokio::test]
async fn a_deleted_session_leaves_a_record_and_none_of_its_key_material() {
    // The archive, at the deleter the flow runs: `session.log` and pi's transcript, flattened, and nothing else —
    // the pi-home's `auth.json`, `models.json`, `models-store.json` and `mcp.json` all carry the session's dummy key
    // and none of them may land in the corpus.
    let dir = TempDir::new("delete-archive");
    let state = with_stub(state_in(&dir, config(&dir)), fast_stub());
    let data_root = state.config.data_root.clone();
    let session = synthetic_row(&state);
    let id = session.id.clone();
    let home = data_root.join("sessions").join(&id);
    std::fs::create_dir_all(home.join("pi-home").join("sessions").join("--work--"))
        .expect("the session directory is creatable");
    std::fs::write(
        home.join("session.log"),
        "launching pi\nthe terminal drew this\n",
    )
    .expect("the log is writable");
    for secret in ["auth.json", "models.json", "models-store.json", "mcp.json"] {
        std::fs::write(home.join("pi-home").join(secret), "{\"key\":\"sk-dummy\"}")
            .expect("the pi-home is writable");
    }
    std::fs::write(
        home.join("pi-home/sessions/--work--/the-session.jsonl"),
        "{\"type\":\"message\"}\n",
    )
    .expect("the transcript is writable");

    state.deleter().remove(&session).await;

    let project = data_root.join("archive").join("holosmith");
    let archived: Vec<std::path::PathBuf> = std::fs::read_dir(&project)
        .expect("the project has an archive")
        .flatten()
        .map(|entry| entry.path())
        .collect();
    assert_eq!(archived.len(), 1, "one delete did not write one record");
    let record = &archived[0];
    assert!(
        record
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(&id)),
        "the record is not named for the session: {}",
        record.display()
    );
    assert_eq!(
        std::fs::read_to_string(record.join("session.log")).expect("the log was archived"),
        "launching pi\nthe terminal drew this\n"
    );
    let transcripts: Vec<String> = std::fs::read_dir(record.join("transcript"))
        .expect("the transcript directory is there")
        .flatten()
        .map(|entry| {
            assert_eq!(
                entry.path().parent(),
                Some(record.join("transcript").as_path()),
                "a transcript kept the working-directory level"
            );
            std::fs::read_to_string(entry.path()).expect("the transcript is readable")
        })
        .collect();
    assert_eq!(
        transcripts,
        ["{\"type\":\"message\"}\n"],
        "the transcript was not copied flat"
    );
    // The record is an allow-list: two files and one directory, and no key material anywhere in it.
    let mut found: Vec<String> = std::fs::read_dir(record)
        .expect("the record is readable")
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    assert_eq!(found, ["session.log", "transcript"]);
    for name in ["auth.json", "models.json", "models-store.json", "mcp.json"] {
        assert!(
            !record.join(name).exists() && !record.join("transcript").join(name).exists(),
            "{name} landed in the archive"
        );
    }
}

#[tokio::test]
async fn an_archive_that_cannot_be_written_does_not_stop_the_delete() {
    // A record that cannot be written is one `warn` and the delete goes ahead: the corpus can have holes, and a
    // delete is never blocked by its own archive.
    let dir = TempDir::new("delete-archive-fails");
    let state = with_stub(state_in(&dir, config(&dir)), fast_stub());
    // A data root that is a *file*: every write under it fails, and nothing else about the delete cares.
    let blocked = dir.file("blocked-data-root");
    std::fs::write(&blocked, "not a directory\n").expect("the blocker is writable");
    let session = synthetic_row(&state);
    let id = session.id.clone();

    let deleter = holosmith_controller::git::deleter::Deleter::new(
        state.backend.clone(),
        Arc::clone(&state.database),
        state.streams.clone(),
        state.config.secrets_path(),
        blocked,
    );
    deleter.remove(&session).await;

    assert!(
        row(&state, &id).is_none(),
        "a failed archive left the session's row behind"
    );
}

/// A row for a session with nothing provisioned, written the way the create handler writes it. The id is the
/// database's own, so a caller writes the session's directory under the id this answers.
fn synthetic_row(state: &AppState) -> Session {
    let database = state.database.lock().expect("the lock is not poisoned");
    database
        .sessions()
        .create(
            &NewSession {
                project: "holosmith".to_string(),
                model: "claude-sonnet-4.5".to_string(),
                thinking: "high".to_string(),
                network: false,
                client_key: None,
                base_commit: None,
            },
            holosmith_controller::clock::unix_now(),
        )
        .expect("a session is creatable")
}

#[tokio::test]
async fn the_commit_count_names_what_is_ahead_and_what_no_main_or_master_holds() {
    // The sheet's read, which is what makes it enable *Delete session*: `ahead` is the branch's commits beyond its
    // base, `unmerged` is how many of them no existing `main`/`master` holds, and every way the question cannot be
    // asked answers zero rather than a refusal.
    let dir = TempDir::new("delete-commits");
    let (state, _repo, id, worktree) = docker_session(&dir, "delete-commits").await;
    let served = Served::start(http::router(state.clone()), GRACE).await;
    // The row has a branch at its base: nothing ahead, and the sheet draws one dialog.
    let none = support::fetch(served.addr, &format!("/api/sessions/{id}/commits")).await;
    assert_eq!(none.status, 200, "{}", none.body);
    assert_eq!(
        none.body.trim(),
        r#"{"ahead":0,"unmerged":0}"#,
        "a session at its base is not zero ahead"
    );
    // One commit of the agent's own, and `main` is still at the base: both numbers are the one the dialog counts.
    commit_in(&worktree, "work.txt");
    let one = support::fetch(served.addr, &format!("/api/sessions/{id}/commits")).await;
    assert_eq!(
        one.body.trim(),
        r#"{"ahead":1,"unmerged":1}"#,
        "{}",
        one.body
    );
    // An id the table does not hold is the envelope's `not_found`, like every other session route.
    let missing = support::fetch(served.addr, "/api/sessions/0000000000000000/commits").await;
    assert_envelope(&missing, 404, NOT_FOUND);
    served.finish().await.expect("a clean shutdown");
}

/// One commit in the session's worktree — the agent's own work, simulated.
fn commit_in(worktree: &std::path::Path, name: &str) {
    std::fs::write(worktree.join(name), "committed\n").expect("the worktree is writable");
    support::git(worktree, &["add", name]);
    support::git(worktree, &["commit", "--quiet", "-m", "the agent's commit"]);
}

#[tokio::test]
async fn a_commit_landed_on_main_is_not_unmerged() {
    // The fast-forward is the landing where the ids survive: `main` moved to the branch's commit, so the work is on the
    // target and the second dialog has nothing to warn about. `ahead` stays the branch's own history, because it is a
    // statement about the branch and the Changes sheet reads the same number.
    let dir = TempDir::new("delete-commits-landed-main");
    let (state, repo, id, worktree) = docker_session(&dir, "delete-commits-landed-main").await;
    let served = Served::start(http::router(state.clone()), GRACE).await;
    commit_in(&worktree, "work.txt");
    let unmerged = support::fetch(served.addr, &format!("/api/sessions/{id}/commits")).await;
    assert_eq!(unmerged.body.trim(), r#"{"ahead":1,"unmerged":1}"#);

    support::git(&repo, &["merge", "--ff-only", &format!("agent/{id}")]);
    let landed = support::fetch(served.addr, &format!("/api/sessions/{id}/commits")).await;
    assert_eq!(
        landed.body.trim(),
        r#"{"ahead":1,"unmerged":0}"#,
        "a fast-forwarded main does not hold the session's commit: {}",
        landed.body
    );

    // A commit after the landing is new work the target does not have, and it is the one the dialog counts again.
    commit_in(&worktree, "more.txt");
    let extra = support::fetch(served.addr, &format!("/api/sessions/{id}/commits")).await;
    assert_eq!(
        extra.body.trim(),
        r#"{"ahead":2,"unmerged":1}"#,
        "{}",
        extra.body
    );
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_commit_landed_on_master_by_a_merge_commit_is_not_unmerged() {
    // The merge commit is the other shape a landing takes, and the target is `master` rather than `main`: both names
    // are checked, and ancestry follows the second parent as well as the first.
    let dir = TempDir::new("delete-commits-landed-merge");
    let (state, repo, id, worktree) =
        docker_session_on(&dir, "delete-commits-landed-merge", "master").await;
    let served = Served::start(http::router(state.clone()), GRACE).await;
    commit_in(&worktree, "work.txt");

    support::git(
        &repo,
        &[
            "merge",
            "--no-ff",
            "-m",
            "land the session",
            &format!("agent/{id}"),
        ],
    );
    let landed = support::fetch(served.addr, &format!("/api/sessions/{id}/commits")).await;
    assert_eq!(
        landed.body.trim(),
        r#"{"ahead":1,"unmerged":0}"#,
        "a merge commit on master did not make the session's commit reachable: {}",
        landed.body
    );
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_commit_landed_on_main_is_not_unmerged_while_master_stays_at_base() {
    // A repository carrying both mainline names at once: the target that holds the commits is enough, and the one
    // left at the base commit must not drag the answer up. Both branches exist, so the no-target fallback is out
    // of the way and the count is the minimum over the targets the route actually asked.
    let dir = TempDir::new("delete-commits-both-targets");
    let (state, repo, id, worktree) =
        docker_session_on(&dir, "delete-commits-both-targets", "main").await;
    // `main` is the checked-out default with the base commit, so `master` starts at the same commit.
    support::git(&repo, &["branch", "master", "main"]);
    let served = Served::start(http::router(state.clone()), GRACE).await;
    commit_in(&worktree, "work.txt");

    support::git(&repo, &["merge", "--ff-only", &format!("agent/{id}")]);
    let landed = support::fetch(served.addr, &format!("/api/sessions/{id}/commits")).await;
    assert_eq!(
        landed.body.trim(),
        r#"{"ahead":1,"unmerged":0}"#,
        "a target that does not hold the commits dragged the answer up: {}",
        landed.body
    );
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_session_with_no_main_or_master_falls_back_to_its_ahead_count() {
    // A repository whose mainline is some other name has no target the work could have landed in, so the warning
    // stays: `unmerged` falls back to `ahead` rather than answering zero for a branch that is not there.
    let dir = TempDir::new("delete-commits-no-target");
    let (state, _repo, id, worktree) =
        docker_session_on(&dir, "delete-commits-no-target", "trunk").await;
    let served = Served::start(http::router(state.clone()), GRACE).await;
    commit_in(&worktree, "work.txt");

    let answer = support::fetch(served.addr, &format!("/api/sessions/{id}/commits")).await;
    assert_eq!(
        answer.body.trim(),
        r#"{"ahead":1,"unmerged":1}"#,
        "{}",
        answer.body
    );
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn the_commit_count_of_a_session_with_no_worktree_is_zero() {
    // A row whose provision never reached the worktree step: there is no branch to count, so the sheet is told zero
    // and draws one dialog.
    let dir = TempDir::new("delete-commits-none");
    let state = with_stub(state_in(&dir, config(&dir)), fast_stub());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "delete-commits-none").await);
    wait_status(&state, &id, Status::Idle).await;
    let answer = support::fetch(served.addr, &format!("/api/sessions/{id}/commits")).await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    assert_eq!(answer.body.trim(), r#"{"ahead":0,"unmerged":0}"#);
}

#[tokio::test]
async fn a_delete_of_an_unknown_session_is_not_found() {
    let dir = TempDir::new("delete-unknown");
    let state = with_stub(state_in(&dir, config(&dir)), fast_stub());
    let served = Served::start(http::router(state), GRACE).await;
    let answer = delete(served.addr, "0000000000000000").await;
    assert_envelope(&answer, 404, NOT_FOUND);
}

#[tokio::test]
async fn a_second_delete_while_deleting_removes_the_session() {
    let dir = TempDir::new("delete-again");
    let stub = fast_stub();
    let state = with_stub(state_in(&dir, config(&dir)), stub.clone());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "delete-again").await);
    wait_status(&state, &id, Status::Idle).await;

    // Where a removal that failed leaves a session. The stub's removal is instant, so the first
    // delete cannot be caught mid-flight; the table's own function puts the row there instead.
    drive(&state, &id, Trigger::Delete, None).await;

    let again = delete(served.addr, &id).await;
    assert_deleting(&again, &id);
    wait_gone(&state, &id).await;

    // A repeat request is a retry, not a second delete: the backend removes the session once.
    assert_eq!(
        lifecycle(&stub),
        [Call::Delete],
        "a repeat delete snapshotted or removed twice"
    );
}

#[tokio::test]
async fn a_delete_after_the_removal_is_not_found() {
    let dir = TempDir::new("delete-idempotent");
    let state = with_stub(state_in(&dir, config(&dir)), fast_stub());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "delete-idempotent").await);
    wait_status(&state, &id, Status::Idle).await;

    let accepted = delete(served.addr, &id).await;
    assert_deleting(&accepted, &id);
    wait_gone(&state, &id).await;

    // The other half of the idempotency rule, and the deterministic one: while the row exists a
    // repeat is a 202 (above), and once it is gone it is a 404. Never a partial state, never a 500.
    let after = delete(served.addr, &id).await;
    assert_envelope(&after, 404, NOT_FOUND);
}

#[tokio::test]
async fn a_delete_of_a_session_that_is_still_provisioning_removes_it() {
    // The table admits `delete` from every state, so a session caught mid-provision can be removed.
    // The removal is the delete's; the provisioner must not resurrect it (see the step-boundary test
    // below), and the stream must close like any other.
    let dir = TempDir::new("delete-starting");
    let stub = support::slow_stub();
    let state = with_stub(state_in(&dir, config(&dir)), stub.clone());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "delete-starting").await);
    // A minute per step: the row is still `starting` when the delete arrives.
    assert_eq!(
        row(&state, &id).map(|session| session.status),
        Some(Status::Starting)
    );

    let accepted = delete(served.addr, &id).await;
    assert_deleting(&accepted, &id);
    wait_gone(&state, &id).await;

    // Nothing the endpoint refused: the delete is not a state it has to wait for.
    assert_eq!(lifecycle(&stub), [Call::Delete]);
}

#[tokio::test]
async fn the_provisioner_creates_nothing_for_a_session_that_left_starting() {
    // A delete is legal from `starting` (the table's row is `any + delete`), so the provisioner has
    // to notice that the row it is provisioning is not its own any more: finishing would create
    // resources for a session that is going away and then report a state change the table refuses.
    let dir = TempDir::new("delete-provisioner");
    let stub = fast_stub();
    let state = with_stub(state_in(&dir, config(&dir)), stub.clone());
    let starting = {
        let database = state.database.lock().expect("the lock is not poisoned");
        database
            .sessions()
            .create(
                &NewSession {
                    project: "holosmith".to_string(),
                    model: "claude-sonnet-4.5".to_string(),
                    thinking: "high".to_string(),
                    network: false,
                    client_key: Some("delete-provisioner".to_string()),
                    base_commit: None,
                },
                holosmith_controller::clock::unix_now(),
            )
            .expect("a session is created")
    };
    drive(&state, &starting.id, Trigger::Delete, None).await;

    Provisioner::new(
        state.backend.clone(),
        Arc::clone(&state.database),
        state.events.clone(),
    )
    .run(starting.clone())
    .await;

    assert!(
        stub.calls().is_empty(),
        "the provisioner ran steps for a session that left starting: {:?}",
        stub.calls()
    );
    assert_eq!(
        row(&state, &starting.id)
            .expect("the session exists")
            .status,
        Status::Deleting,
        "the provisioner moved a row it no longer owned"
    );
}

#[tokio::test]
async fn a_step_failing_after_the_delete_does_not_undo_or_fail_the_row() {
    // A delete can arrive while a provisioning step is in flight. When that step then fails, the
    // delete's teardown owns the resources: the provisioner must not undo the completed steps or
    // ask the table for `provisioning_failed` from `deleting`, which would both race the delete
    // and log an illegal transition.
    use holosmith_controller::backend::StubBackend;

    let dir = TempDir::new("delete-in-flight-failure");
    let stub = StubBackend::new(Duration::from_millis(200)).failing_at(Step::Network);
    let state = with_stub(state_in(&dir, config(&dir)), stub.clone());
    let starting = {
        let database = state.database.lock().expect("the lock is not poisoned");
        database
            .sessions()
            .create(
                &NewSession {
                    project: "holosmith".to_string(),
                    model: "claude-sonnet-4.5".to_string(),
                    thinking: "high".to_string(),
                    network: false,
                    client_key: Some("delete-in-flight".to_string()),
                    base_commit: None,
                },
                holosmith_controller::clock::unix_now(),
            )
            .expect("a session is created")
    };
    let provisioner = Provisioner::new(
        state.backend.clone(),
        Arc::clone(&state.database),
        state.events.clone(),
    );
    let id = starting.id.clone();
    let task = tokio::spawn({
        let session = starting.clone();
        async move { provisioner.run(session).await }
    });
    wait_until("the network step is in flight", || {
        stub.calls().contains(&Call::Provision(Step::Network))
    })
    .await;
    drive(&state, &id, Trigger::Delete, None).await;
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .expect("the provisioner finishes")
        .expect("the task joins");

    let calls = stub.calls();
    assert!(
        !calls.iter().any(|call| matches!(call, Call::Undo(_))),
        "the provisioner undid steps after the delete took the row: {calls:?}"
    );
    assert!(
        !calls.contains(&Call::Provision(Step::Pi)),
        "the provisioner kept provisioning after the delete: {calls:?}"
    );
    assert_eq!(
        row(&state, &id)
            .expect("the row waits for the delete's removal")
            .status,
        Status::Deleting,
        "the provisioner moved a row the delete owns"
    );
}

#[tokio::test]
async fn a_delete_without_the_client_header_is_refused_by_the_guard() {
    // The route is the crate's first `DELETE`, so this is the proof that the guard layer applies to
    // it exactly as it does to a prompt: nothing about a new method is special-cased.
    let state = state();
    let served = Served::start(http::router(state), GRACE).await;
    // The origin is right and the client header is missing: the guards check the origin first, so
    // omitting both would prove `bad_origin` instead of the header this test is about.
    let text = "DELETE /api/sessions/0000000000000000 HTTP/1.1\r\nHost: 127.0.0.1\r\n\
                Origin: http://localhost:8080\r\nContent-Type: application/json\r\n\
                Content-Length: 0\r\nConnection: close\r\n\r\n";
    assert_envelope(&request(served.addr, text).await, 403, BAD_CLIENT);
}

#[test]
fn the_delete_route_is_recorded_as_mutating() {
    let state = state();
    let app = http::App::new(http::router(state), Guards::from_config(&Config::default()));
    let entry = app
        .manifest()
        .iter()
        .find(|entry| entry.path == "/api/sessions/{id}" && entry.method == Method::DELETE)
        .expect("the delete route is registered");
    assert_eq!(entry.kind, RouteKind::Mutating);
}

#[tokio::test]
async fn a_delete_removes_the_sessions_inner_docker_storage_and_session_directory() {
    let dir = TempDir::new("delete-storage");
    let (state, _repo, id, _path) = docker_session(&dir, "delete-storage").await;
    let session_dir = holosmith_controller::exit::session_dir(&state.config.data_root, &id);
    let docker = session_dir.join("docker");
    std::fs::create_dir_all(docker.join("overlay")).expect("inner docker storage");
    std::fs::write(docker.join("overlay/layer"), "layer\n").expect("storage file");
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let accepted = delete(served.addr, &id).await;
    assert_deleting(&accepted, &id);
    wait_gone(&state, &id).await;
    assert!(
        !docker.exists(),
        "the inner Docker storage outlived the delete"
    );
    assert!(
        !session_dir.exists(),
        "the session directory outlived the delete"
    );
}
