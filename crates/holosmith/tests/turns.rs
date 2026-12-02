//! One prompt, one turn: `POST /api/sessions/{id}/prompt` answers 202 with the now-`running` row,
//! the stub's script arrives as events, `agent_settled` takes the session back to `idle`, and
//! `last_active_at` moves at both ends.
//!
//! Every refusable state is produced the way the server produces it: `starting` by prompting a
//! session the slow stub has not finished provisioning, `running` by prompting twice, and `stopped`
//! and `error` by driving the one state function directly — there is no endpoint for either yet
//! The turn itself is read off the wire, because the stream is what a
//! browser sees.
//!
//! The one ending no endpoint can produce is a runner that outlived its turn: a prompt spawns a runner
//! and nothing ever waits for the previous one, so that interleaving is driven directly, with
//! `Turn::run` and the generation the prompt left behind (ADR-0020).

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::http::Method;
use holosmith::backend::{Backends, Call, StubBackend};
use holosmith::clock;
use holosmith::config::Config;
use holosmith::events::WriterOptions;
use holosmith::http::error::{
    BAD_BODY, NOT_FOUND, SESSION_ERROR, SESSION_RUNNING, SESSION_STARTING, SESSION_STOPPED,
};
use holosmith::http::{self, AppState, Guards, RouteKind};
use holosmith::ladder::{Ending, FORCED_ABORT, Ladder};
use holosmith::sessions::state::{Transitioner, Trigger};
use holosmith::sessions::{NewSession, Session, SessionTurn, Status};
use holosmith::turn::Turn;
use serde_json::Value;

mod support;
use support::{
    PATIENCE, Response, Served, Sse, TempDir, fast_stub, request, state, state_in,
    state_with_writer, with_stub,
};

/// The drain deadline a test gives `serve`: a socket it forgot to drop cannot hold the server for
/// the production ten seconds.
const GRACE: Duration = Duration::from_millis(100);

const ORIGIN: &str = "http://localhost:8080";

const BODY: &str = r#"{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}"#;

const PROMPT: &str = r#"{"prompt":"read the app shell"}"#;

/// A stub that spends `millis` on each provisioning step *and* on each frame of a turn, so a test can
/// watch a turn happen. A hundred milliseconds is the smallest pace that also guarantees the turn
/// spans a whole second, which is what `last_active_at`'s second resolution needs to see it move.
fn paced(millis: u64) -> StubBackend {
    StubBackend::new(Duration::from_millis(millis))
}

/// One create, the way the app's own client sends it.
async fn post_create(addr: SocketAddr, key: &str) -> Response {
    let text = format!(
        "POST /api/sessions HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {ORIGIN}\r\n\
         Content-Type: application/json\r\nX-Holosmith-Client: 1\r\nIdempotency-Key: {key}\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{BODY}",
        BODY.len()
    );
    request(addr, &text).await
}

/// One prompt, with the headers the guards require on a request that changes something.
async fn post_prompt(addr: SocketAddr, id: &str, body: &str) -> Response {
    let text = format!(
        "POST /api/sessions/{id}/prompt HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {ORIGIN}\r\n\
         Content-Type: application/json\r\nX-Holosmith-Client: 1\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
    request(addr, &text).await
}

/// The `id` a create answered with, so a test can name the session it just made.
fn created_id(response: &Response) -> String {
    assert_eq!(response.status, 202, "{}", response.body);
    let body: Value = serde_json::from_str(&response.body).expect("a create answers JSON");
    body["id"]
        .as_str()
        .expect("the response names an id")
        .to_string()
}

/// A response that must be the ADR-0008 envelope for `code`: status, `content-type` and code, all
/// three, because a status-only assertion is how the wrong code ships.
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

fn row(state: &AppState, id: &str) -> Session {
    let database = state.database.lock().expect("the lock is not poisoned");
    database
        .sessions()
        .get(id)
        .expect("the row reads")
        .expect("the session exists")
}

/// Poll `condition` — a state the server reaches on its own — until it holds.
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

/// Wait until the session is `idle`, which for a fast stub is its provisioned state and for a paced
/// one is the end of the turn.
async fn wait_idle(state: &AppState, id: &str) {
    wait_until("the session reached idle", || {
        row(state, id).status == Status::Idle
    })
    .await;
}

/// Move a session with the one state function, the way the stories that own those moves will:
/// `stopped` needs the endpoint and `error` needs a failed turn or a dead container.
async fn drive(state: &AppState, id: &str, trigger: Trigger) {
    Transitioner::new(Arc::clone(&state.database), state.events.clone())
        .apply(id, trigger, None)
        .await
        .expect("the move is in the table");
}

// ---- the accepted prompt -------------------------------------------------------------

#[tokio::test]
async fn a_prompt_answers_the_running_row_and_a_second_prompt_is_refused() {
    let dir = TempDir::new("turns-accepted");
    let state = with_stub(state_in(&dir, Config::default()), paced(100));
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "turns-accepted").await);
    wait_idle(&state, &id).await;

    let accepted = post_prompt(served.addr, &id, PROMPT).await;
    assert_eq!(accepted.status, 202, "{}", accepted.body);
    assert_eq!(
        accepted.header("content-type"),
        Some("application/json"),
        "{}",
        accepted.body
    );
    let body: Value = serde_json::from_str(&accepted.body).expect("the answer is JSON");
    // The answer is the row, now `running`: D4's rule, and what a client refetches after a 202.
    assert_eq!(body["status"], "running", "{}", accepted.body);
    assert_eq!(body["id"], id.as_str());
    assert!(
        !body.as_object().expect("one object").contains_key("events"),
        "one row carries no events key: {}",
        accepted.body
    );

    // A second prompt while that turn runs: the session is not idle, and the code names the state.
    let refused = post_prompt(served.addr, &id, PROMPT).await;
    assert_envelope(&refused, 409, SESSION_RUNNING);

    // The stub's script settles the turn on its own, and nothing else moves the session.
    wait_idle(&state, &id).await;
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn the_turn_settles_the_session_and_moves_last_active_at() {
    let dir = TempDir::new("turns-activity");
    let stub = paced(100);
    let state = with_stub(state_in(&dir, Config::default()), stub.clone());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "turns-activity").await);
    wait_idle(&state, &id).await;
    let before = row(&state, &id).last_active_at;

    let accepted = post_prompt(served.addr, &id, PROMPT).await;
    assert_eq!(accepted.status, 202, "{}", accepted.body);
    wait_idle(&state, &id).await;

    let after = row(&state, &id);
    assert_eq!(after.status, Status::Idle, "agent_settled is the way out");
    assert_eq!(after.status_reason, None);
    // Strictly increasing: the runner touches at the prompt and again at the settle, and a paced turn
    // spans at least one second, so a resolution of one second can see both.
    assert!(
        after.last_active_at > before,
        "last_active_at did not move: {before} -> {}",
        after.last_active_at
    );
    // every `agent_settled` takes a WIP snapshot before the row moves. This is the only test
    // that names the site; deleting the call in `Turn::finished` must make it red.
    assert!(
        stub.calls().contains(&Call::Snapshot),
        "the settle did not snapshot: {:?}",
        stub.calls()
    );
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_snapshot_that_fails_does_not_turn_a_finished_turn_into_an_error() {
    // the other half: a git failure is reported in the log and does not change the turn's ending. The
    // session finished its work; losing that fact because a ref could not be written would be worse than a
    // missing ref (the delete's `409 unsaved_work` is where a failure is a refusal).
    let dir = TempDir::new("turns-snapshot-fails");
    let stub = fast_stub().failing_snapshot();
    let state = with_stub(state_in(&dir, Config::default()), stub.clone());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "turns-snapshot-fails").await);
    wait_idle(&state, &id).await;
    let accepted = post_prompt(served.addr, &id, PROMPT).await;
    assert_eq!(accepted.status, 202, "{}", accepted.body);
    wait_idle(&state, &id).await;
    let after = row(&state, &id);
    assert_eq!(after.status, Status::Idle, "the turn's own ending won");
    assert_eq!(after.status_reason, None);
    assert!(
        stub.calls().contains(&Call::Snapshot),
        "the settle did not try the snapshot"
    );
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn the_stream_carries_the_scripts_six_kinds_in_order_and_the_turn_settles() {
    let dir = TempDir::new("turns-stream");
    // A hundred milliseconds a frame, which is four times the writer's 25 ms commit: the pace below is what makes
    // the seven scripted deltas seven rows, so it has to be a multiple of the batch and not a hair above it.
    let state = with_stub(state_in(&dir, Config::default()), paced(100));
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "turns-stream").await);
    wait_idle(&state, &id).await;

    let accepted = post_prompt(served.addr, &id, PROMPT).await;
    assert_eq!(accepted.status, 202, "{}", accepted.body);

    // The whole stream from its first seq: the provisioning of this session, then the turn.
    let mut stream = Sse::connect(served.addr, &id, None).await;
    assert_eq!(stream.status, 200, "the stream opens");
    let mut frames = Vec::new();
    let settled = loop {
        let frame = stream.next_block(PATIENCE).await.expect("the stream runs");
        let is_settle = frame.kind.as_deref() == Some("session.status")
            && frame.data.contains(r#""from":"running","to":"idle""#);
        frames.push(frame);
        if is_settle {
            break frames.len() - 1;
        }
        assert!(
            frames.len() < 64,
            "the turn never settled: {} frames",
            frames.len()
        );
    };

    let start = frames
        .iter()
        .position(|frame| frame.kind.as_deref() == Some("turn.start"))
        .expect("the turn's start is an event of its own");
    // The row moved before the first frame of the turn: the status event that says `running` comes
    // before `turn.start` (D4).
    let running = frames
        .iter()
        .position(|frame| {
            frame.kind.as_deref() == Some("session.status")
                && frame.data.contains(r#""from":"idle","to":"running""#)
        })
        .expect("the prompt's transition is in the stream");
    assert!(running < start, "the turn started before the row moved");

    // The six kinds, in the order the script emits them, with repeats collapsed.
    let mut kinds: Vec<&str> = Vec::new();
    for frame in &frames[start..] {
        let kind = frame.kind.as_deref().expect("every frame names its kind");
        if kinds.last() != Some(&kind) {
            kinds.push(kind);
        }
    }
    assert_eq!(
        kinds,
        [
            "turn.start",
            "message.delta",
            "tool.start",
            "tool.end",
            "message.delta",
            "message.end",
            "turn.end",
            "session.status",
        ],
        "the turn's kinds, in order"
    );
    assert_eq!(settled, frames.len() - 1, "the settle is the last frame");

    // One message id for the turn, one tool id for its tool call, and the usage on the message.
    let payload = |index: usize| -> Value {
        serde_json::from_str(&frames[index].data).expect("a payload is JSON")
    };
    let message_id = |index: usize| -> String {
        payload(index)["message_id"]
            .as_str()
            .expect("a delta names its message")
            .to_string()
    };
    let turn = &frames[start..settled];
    let deltas: Vec<usize> = (0..turn.len())
        .filter(|index| turn[*index].kind.as_deref() == Some("message.delta"))
        .collect();
    // Seven, because this test paces one frame per 100 ms and the writer commits every 25 ms: the stub's
    // scripted deltas each land in their own batch, which is exactly the case coalescing leaves alone. The pace is
    // a multiple of that window rather than a hair above it — at 30 ms the margin was 5 ms, and a scheduling delay
    // under load merged two deltas into one row, so a run asserted 6 where the script wrote 7. A pace below the
    // window would make this a smaller number still, and the assertion would have to say what it meant instead.
    assert_eq!(deltas.len(), 7, "three thinking, two text, two text again");
    let first = message_id(start + deltas[0]);
    assert!(
        first.starts_with("msg-"),
        "the stub mints `msg-<n>`: {first}"
    );
    for index in &deltas {
        assert_eq!(message_id(start + index), first, "one id per turn");
    }
    let first_thinking = payload(start + deltas[0]);
    assert_eq!(
        first_thinking["kind"], "thinking",
        "the script thinks first"
    );
    let tool_start = frames
        .iter()
        .position(|frame| frame.kind.as_deref() == Some("tool.start"))
        .expect("a tool call starts");
    let tool_end = frames
        .iter()
        .position(|frame| frame.kind.as_deref() == Some("tool.end"))
        .expect("a tool call ends");
    assert_eq!(
        payload(tool_start)["tool_id"],
        payload(tool_end)["tool_id"],
        "the tool's end names the call its start made"
    );
    assert_eq!(payload(tool_start)["name"], "read_file");
    assert_eq!(payload(tool_end)["name"], "read_file");
    let ended = frames
        .iter()
        .position(|frame| frame.kind.as_deref() == Some("message.end"))
        .expect("a message ends");
    assert_eq!(payload(ended)["message_id"], first.as_str());
    assert_eq!(payload(ended)["usage"]["in"], 1200);
    assert_eq!(payload(ended)["usage"]["out"], 340);

    served.finish().await.expect("a clean shutdown");
}

// ---- a runner's own turn -------------------------------------------------------------

/// The row and the turn it is running: what a runner is handed, and what every ending names.
fn turn_of(state: &AppState, id: &str) -> SessionTurn {
    let database = state.database.lock().expect("the lock is not poisoned");
    database
        .sessions()
        .turn(id)
        .expect("the row reads")
        .expect("the session exists")
}

/// Every committed event of `session` as `(seq, kind, payload)`, in seq order.
fn events(state: &AppState, session: &str) -> Vec<(i64, String, Value)> {
    let database = state.database.lock().expect("the lock is not poisoned");
    database
        .events()
        .read_since(session, 0, 200)
        .expect("the events read")
        .into_iter()
        .map(|event| {
            (
                event.seq,
                event.kind,
                serde_json::from_str(&event.payload).expect("a payload is JSON"),
            )
        })
        .collect()
}

/// Every committed `session.status` whose `from` is `running`: one per ended turn, in seq order.
fn endings(state: &AppState, id: &str) -> Vec<(i64, String, Value)> {
    events(state, id)
        .into_iter()
        .filter(|(_, kind, payload)| kind == "session.status" && payload["from"] == "running")
        .collect()
}

/// A session driven to `running` by the test itself: `starting -> idle -> running` through the one state
/// function, because the prompt endpoint would also spawn a runner and the test would then be racing its
/// own turn.
async fn running(state: &AppState, key: &str) -> Session {
    let new = NewSession {
        project: "holosmith".to_string(),
        model: "claude-sonnet-4.5".to_string(),
        thinking: "high".to_string(),
        network: false,
        client_key: Some(key.to_string()),
        base_commit: None,
    };
    let created = {
        let now = clock::unix_now();
        let database = state.database.lock().expect("the lock is not poisoned");
        database
            .sessions()
            .create(&new, now)
            .expect("the row inserts")
    };
    drive(state, &created.id, Trigger::PiReady).await;
    drive(state, &created.id, Trigger::Prompt).await;
    created
}

/// The runner a served process would build, with the grace `AppState` gave it and no token ceiling: this
/// section is about a turn's ownership, and `tests/token_budget.rs` owns the budget.
fn runner(state: &AppState, stub: &StubBackend) -> Turn {
    Turn::new(
        Backends::Stub(stub.clone()),
        Arc::clone(&state.database),
        state.events.clone(),
        GRACE,
        None,
    )
}

#[tokio::test]
async fn a_superseded_runners_ending_does_not_reach_the_turn_that_followed_it() {
    // The runner ends its turn with `agent_settled`, `abort_completed` or `unexpected_exit`, and all three
    // are legal from `running` whatever turn holds the row — so a runner that outlived its turn wrote its
    // ending onto the next turn's row, after that turn's prompt was accepted, and took its WIP snapshot of
    // the worktree turn 2 was writing. The generation the prompt gave the runner is what refuses it, and
    // both of its halves are asserted here: the row is still turn 2's, and no `Call::Snapshot` is recorded
    // for the worktree turn 2 is writing (ADR-0020).
    //
    // **The order is by construction, not by a clock.** The stub answers a stop at its next frame, so a
    // turn of the stub's that is in flight cannot outlive the forced rung: the row's trip through the
    // ladder and back to `running` is what this test drives first, and turn 1's runner answers second by
    // being awaited second. The climb is the operator's abort's, reason and grace included.
    let dir = TempDir::new("turns-runner-superseded");
    // The hung agent, so rung 2 fires; a frame of 20 ms, so the resumed session's four steps are a beat.
    let stub = paced(20).ignoring_abort();
    let state = with_stub(state_in(&dir, Config::default()), stub.clone());
    let session = running(&state, "runner-superseded").await;
    let first = turn_of(&state, &session.id);

    // Turn 1 ends under the ladder: rung 1 is ignored, so rung 2 records the stop and the resume that
    // follows it brings the session back.
    let ladder = Ladder::new(
        state.backend.clone(),
        Arc::clone(&state.database),
        state.events.clone(),
        GRACE,
    );
    assert_eq!(
        ladder.climb(&first.session, first.turn, FORCED_ABORT).await,
        Ending::Forced,
        "the stub ignored the abort, so the climb had to force the stop"
    );
    wait_until("the ladder brought the session back", || {
        row(&state, &session.id).status == Status::Idle
    })
    .await;

    // Turn 2: the operator's prompt takes the row, which makes it a different turn.
    drive(&state, &session.id, Trigger::Prompt).await;
    let second = turn_of(&state, &session.id);
    assert_ne!(
        second.turn, first.turn,
        "the prompt did not take a new turn, so nothing here is a superseded runner"
    );
    assert_eq!(second.session.status, Status::Running);
    let ended_before = endings(&state, &session.id).len();
    let asked = stub.calls().len();

    // Now turn 1's runner answers, with the generation the prompt gave it. Its turn is the stub's to run
    // — a stop request left by a turn that is over is cleared when the next turn starts — so it settles
    // over turn 2's row.
    runner(&state, &stub)
        .run(first.session.clone(), "first".to_string(), first.turn)
        .await;

    // The row is still turn 2's, and nothing about turn 1's ending is on it.
    let after = turn_of(&state, &session.id);
    assert_eq!(
        after.session.status,
        Status::Running,
        "turn 1's runner ended the turn that held the row"
    );
    assert_eq!(
        after.session.status_reason, None,
        "turn 1's ending was written onto turn 2's row"
    );
    assert_eq!(
        after.turn, second.turn,
        "the row was handed to another turn"
    );

    // The snapshot is the other half: the git command must not run over the worktree turn 2 is writing.
    let calls: Vec<Call> = stub.calls()[asked..].to_vec();
    assert!(
        calls.contains(&Call::StartTurn),
        "turn 1's runner never ran its turn, so the snapshot assertion would be vacuous: {calls:?}"
    );
    assert!(
        !calls.contains(&Call::Snapshot),
        "turn 1's runner snapshotted the worktree turn 2 is writing: {calls:?}"
    );

    // And no `agent_settled` — no ending at all — reached the log over turn 2's row. The writer commits on
    // its own tick (ADR-0013), so an ending that had been applied is committed within a few of them.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        endings(&state, &session.id).len(),
        ended_before,
        "an event carries turn 1's ending: {:?}",
        endings(&state, &session.id)
    );
}

// ---- the refusals --------------------------------------------------------------------

#[tokio::test]
async fn a_prompt_while_the_session_is_starting_names_that_state() {
    // The harness's slow stub keeps the session `starting` while this test looks, so nothing has to
    // be raced to see the state.
    let dir = TempDir::new("turns-starting");
    let state = state_in(&dir, Config::default());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "turns-starting").await);
    assert_eq!(row(&state, &id).status, Status::Starting);

    let refused = post_prompt(served.addr, &id, PROMPT).await;
    assert_envelope(&refused, 409, SESSION_STARTING);
    assert_eq!(
        row(&state, &id).status,
        Status::Starting,
        "a refusal changes nothing"
    );
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_prompt_on_a_stopped_session_is_refused_with_session_stopped() {
    let dir = TempDir::new("turns-stopped");
    let state = with_stub(state_in(&dir, Config::default()), fast_stub());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "turns-stopped").await);
    wait_idle(&state, &id).await;
    drive(&state, &id, Trigger::Evict).await;

    let refused = post_prompt(served.addr, &id, PROMPT).await;
    assert_envelope(&refused, 409, SESSION_STOPPED);
    assert_eq!(row(&state, &id).status, Status::Stopped);
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_prompt_on_a_failed_session_is_refused_with_session_error() {
    let dir = TempDir::new("turns-error");
    let state = with_stub(state_in(&dir, Config::default()), fast_stub());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "turns-error").await);
    wait_idle(&state, &id).await;
    // `idle + unexpected_exit` is the table's row for a session that lost its container (spec item
    // 6). The reason is the operator's explanation, so it rides along.
    Transitioner::new(Arc::clone(&state.database), state.events.clone())
        .apply(&id, Trigger::UnexpectedExit, Some("the container exited"))
        .await
        .expect("the move is in the table");

    let refused = post_prompt(served.addr, &id, PROMPT).await;
    assert_envelope(&refused, 409, SESSION_ERROR);
    assert_eq!(row(&state, &id).status, Status::Error);
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_prompt_for_an_unknown_session_is_not_found() {
    let dir = TempDir::new("turns-missing");
    let served = Served::start(http::router(state_in(&dir, Config::default())), GRACE).await;
    let refused = post_prompt(served.addr, "0000000000000000", PROMPT).await;
    assert_envelope(&refused, 404, NOT_FOUND);
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_prompt_body_of_the_wrong_shape_is_bad_body_before_anything_else() {
    let dir = TempDir::new("turns-bad-body");
    let state = with_stub(state_in(&dir, Config::default()), fast_stub());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "turns-bad-body").await);
    wait_idle(&state, &id).await;

    for body in [
        "{}",
        r#"{"prompt":""}"#,
        r#"{"prompt":42}"#,
        "[]",
        r#"{"prompt":"p","extra":1}"#,
    ] {
        let refused = post_prompt(served.addr, &id, body).await;
        assert_envelope(&refused, 422, BAD_BODY);
    }
    // The body is decided first, so an unknown session with a bad body is still `bad_body`: the row
    // is never read for a request that cannot be a prompt.
    let refused = post_prompt(served.addr, "0000000000000000", "not json").await;
    assert_envelope(&refused, 422, BAD_BODY);
    assert_eq!(
        row(&state, &id).status,
        Status::Idle,
        "no refusal started a turn"
    );
    served.finish().await.expect("a clean shutdown");
}

#[test]
fn the_prompt_route_is_recorded_mutating() {
    // Not observable from outside, so it is read from the manifest `Routes::post` fills: a prompt
    // changes a session's state, so it must pass every guard and be recorded as mutating.
    let app = http::App::new(
        http::router(state()),
        Guards::from_config(&Config::default()),
    );
    let entry = app
        .manifest()
        .iter()
        .find(|entry| entry.path == "/api/sessions/{id}/prompt" && entry.method == Method::POST)
        .expect("the prompt is a registered route");
    assert_eq!(entry.kind, RouteKind::Mutating);
}

#[tokio::test]
async fn a_burst_of_deltas_is_fewer_rows_than_frames_and_keeps_its_text() {
    //  on the live path: the stub's script emits seven deltas, and they arrive inside **one** commit —
    // the writer is given a two-second window here, which is longer than a whole zero-paced turn, so "inside
    // one commit" is a fact of this test rather than a hope about the host's speed. The log therefore holds
    // the script's three *runs* (thinking, then text, then text after the tool call) rather than seven rows,
    // and the words are all still there in the order they were said.
    //
    // The window is the assertion's premise: with the production 25 ms the turn can straddle a commit, and
    // then two rows of one message and kind may legitimately sit next to each other — coalescing is a rule
    // about one batch, not about the log's adjacency (ADR-0031). A test that asserted adjacency at 25 ms
    // would fail a correct implementation on a slow machine.
    let dir = TempDir::new("turns-coalescing");
    let state = with_stub(
        state_with_writer(
            &dir,
            Config::default(),
            WriterOptions {
                commit_interval: Duration::from_secs(2),
            },
        ),
        paced(0),
    );
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "turns-coalescing").await);
    wait_idle(&state, &id).await;

    let accepted = post_prompt(served.addr, &id, PROMPT).await;
    assert_eq!(accepted.status, 202, "{}", accepted.body);
    wait_idle(&state, &id).await;
    // The row can be ahead of the writer's commit (ADR-0013), so wait for the turn's last event.
    wait_until("the turn's frames are committed", || {
        let database = state.database.lock().expect("the lock is not poisoned");
        database
            .events()
            .read_since(&id, 0, 100)
            .expect("the log reads")
            .iter()
            .any(|event| event.kind == "turn.end")
    })
    .await;

    let events: Vec<(String, String)> = {
        let database = state.database.lock().expect("the lock is not poisoned");
        database
            .events()
            .read_since(&id, 0, 100)
            .expect("the log reads")
            .into_iter()
            .map(|event| (event.kind, event.payload))
            .collect()
    };
    let payload = |text: &str| -> serde_json::Value {
        serde_json::from_str(text).expect("a payload is JSON")
    };
    // One commit, so the log's adjacency *is* batch adjacency here: two consecutive events that the rule
    // would have merged are a batch that failed to coalesce. (At the production window this loop would be
    // wrong — see this test's opening comment.)
    for pair in events.windows(2) {
        if pair[0].0 != "message.delta" || pair[1].0 != "message.delta" {
            continue;
        }
        let (one, two) = (payload(&pair[0].1), payload(&pair[1].1));
        assert!(
            one["message_id"] != two["message_id"] || one["kind"] != two["kind"],
            "two consecutive events are deltas of one message and kind: {pair:?}"
        );
    }
    let deltas: Vec<(String, String, String)> = events
        .iter()
        .filter(|(kind, _)| kind == "message.delta")
        .map(|(_, text)| {
            let payload = payload(text);
            (
                payload["message_id"]
                    .as_str()
                    .expect("a delta names its message")
                    .to_string(),
                payload["kind"]
                    .as_str()
                    .expect("a delta names its kind")
                    .to_string(),
                payload["text"]
                    .as_str()
                    .expect("a delta carries its text")
                    .to_string(),
            )
        })
        .collect();
    assert!(
        deltas.len() < 7,
        "seven scripted deltas are {} rows, so nothing coalesced",
        deltas.len()
    );
    assert_eq!(
        deltas.len(),
        3,
        "the script's three runs are not three rows: {deltas:#?}"
    );
    assert!(
        deltas.iter().all(|(id, _, _)| *id == deltas[0].0),
        "one turn is one message id: {deltas:#?}"
    );
    assert_eq!(
        deltas
            .iter()
            .map(|(_, kind, _)| kind.as_str())
            .collect::<Vec<_>>(),
        ["thinking", "text", "text"],
        "the runs are the script's three"
    );
    // The first and last things the script says survived the merge, in order.
    assert!(
        deltas[0].2.starts_with("The prompt names the app shell."),
        "the first thinking sentence was lost: {:?}",
        deltas[0].2
    );
    assert!(
        deltas[2].2.ends_with("Nothing else in it moved."),
        "the last text sentence was lost: {:?}",
        deltas[2].2
    );
    served.finish().await.expect("a clean shutdown");
}
