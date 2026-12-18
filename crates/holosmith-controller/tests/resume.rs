//! Resume: `POST /api/sessions/{id}/resume` answers 202 with the row now `starting`, the
//! provisioner walks it back to `idle`, and nothing else about the session changes — the id, the events
//! and the worktree path are what a stop leaves alone.
//!
//! **The stop is the table's.** Nothing in the API stops a session on its own account: the spec makes `stopped`
//! reachable from `idle` by `evict`, `idle_stop` and `drain`, and the API table lists no stop endpoint. The one path
//! that does stop one is the **eviction** — a create's, and since ADR-0154 a resume's — so the case at the cap uses it
//! as its victim's producer and drives the one state function everywhere else. This file owns the way back.

use std::net::SocketAddr;
use std::time::Duration;

use axum::http::Method;
use holosmith_controller::backend::{Step, StubBackend};
use holosmith_controller::config::Config;
use holosmith_controller::http::error::{CAP_REACHED, NOT_FOUND, SESSION_IDLE, SESSION_STARTING};
use holosmith_controller::http::{self, AppState, Guards, RouteKind};
use holosmith_controller::state::sessions::state::{Transitioner, Trigger};
use holosmith_controller::state::sessions::{Session, Status};
use serde_json::Value;

mod support;
use support::{
    PATIENCE, Response, Served, TempDir, fast_stub, request, state, state_in, with_stub,
};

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

/// One resume: a POST with no body, but with the two headers every mutating request carries.
async fn post_resume(addr: SocketAddr, id: &str) -> Response {
    let text = format!(
        "POST /api/sessions/{id}/resume HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {ORIGIN}\r\n\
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
        row(state, id).status == want
    })
    .await;
}

/// Move a session with the one state function, the way the policies that stop a session will, with the
/// reason that policy records. The reason is explicit because the demo's claim is "stopped *with a
/// reason*": a stop with `None` would let a regression that dropped the reason pass every test.
async fn drive(state: &AppState, id: &str, trigger: Trigger, reason: Option<&str>) {
    Transitioner::new(std::sync::Arc::clone(&state.database), state.events.clone())
        .apply(id, trigger, reason)
        .await
        .expect("the move is in the table");
}

#[tokio::test]
async fn a_resume_answers_the_starting_row_and_provisions_back_to_idle() {
    let dir = TempDir::new("resume-round-trip");
    let state = with_stub(state_in(&dir, Config::default()), fast_stub());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "resume-round-trip").await);
    wait_status(&state, &id, Status::Idle).await;

    drive(&state, &id, Trigger::IdleStop, Some("idle_stop")).await;
    let stopped = row(&state, &id);
    assert_eq!(stopped.status, Status::Stopped);
    assert!(
        stopped.stopped_at.is_some(),
        "stopped_at moves with the state"
    );
    // The stop's reason is on the row, and the resume is what clears it: this is the half of the demo
    // that "stopped with a reason" means, and the half a stale reason would break.
    assert_eq!(stopped.status_reason.as_deref(), Some("idle_stop"));
    // The row can be ahead of its events (the writer commits on its own tick), and a prefix assertion
    // over an empty log would pass vacuously: wait for the provisioning's `starting -> idle` before
    // capturing, and require that something is actually there.
    wait_until("the provisioning's events are committed", || {
        events(&state, &id)
            .iter()
            .any(|(_, kind, payload)| kind == "session.status" && payload["to"] == "idle")
    })
    .await;
    let before = events(&state, &id);
    assert!(
        !before.is_empty(),
        "the log was empty before the stop, so nothing would prove what survived"
    );
    let worktree = stopped.worktree.clone();

    let accepted = post_resume(served.addr, &id).await;
    assert_eq!(accepted.status, 202, "{}", accepted.body);
    assert_eq!(
        accepted.header("content-type"),
        Some("application/json"),
        "{}",
        accepted.body
    );
    let body: Value = serde_json::from_str(&accepted.body).expect("the answer is JSON");
    // The row the 202 answers with is `starting`: the transition is the handler's, the provisioning is
    // the background task's, and the click never waits for a step.
    assert_eq!(body["status"], "starting", "{}", accepted.body);
    assert_eq!(body["id"], id.as_str());

    wait_status(&state, &id, Status::Idle).await;
    let resumed = row(&state, &id);
    assert_eq!(resumed.id, id, "the same session came back");
    assert_eq!(resumed.status_reason, None);
    assert_eq!(
        resumed.stopped_at, None,
        "leaving `stopped` clears stopped_at"
    );
    assert_eq!(resumed.worktree, worktree, "the worktree path is unchanged");

    // The history survived: every event the stop left is a prefix of the log now, so the transcript a
    // client replays is the whole session, not what came after the resume. The row reached `idle` above
    // and its events are one commit behind, so wait for the resume's own transition first.
    wait_until("the resume's events are committed", || {
        events(&state, &id).iter().any(|(_, kind, payload)| {
            kind == "session.status" && payload["from"] == "stopped" && payload["to"] == "starting"
        })
    })
    .await;
    let after = events(&state, &id);
    assert!(
        after.len() > before.len(),
        "the resume emitted no events: {} -> {}",
        before.len(),
        after.len()
    );
    assert_eq!(
        &after[..before.len()],
        &before[..],
        "the events before the resume were not a prefix of the log after it"
    );
    // And the resume's own report is in the log: `stopped -> starting` then `starting -> idle`.
    let transitions: Vec<(String, String)> = after
        .iter()
        .filter(|(_, kind, _)| kind == "session.status")
        .map(|(_, _, payload)| {
            (
                payload["from"].as_str().unwrap_or_default().to_string(),
                payload["to"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect();
    assert!(
        transitions.contains(&("stopped".to_string(), "starting".to_string())),
        "no `stopped -> starting` in the log: {transitions:?}"
    );
    assert!(
        transitions.contains(&("starting".to_string(), "idle".to_string())),
        "no `starting -> idle` in the log: {transitions:?}"
    );
    // The demo for the happy path that `serve` cannot reach yet (nothing in the API stops a session):
    // `cargo test --test resume a_resume_answers -- --nocapture` prints the round trip.
    println!("the resume, as the log records it (id {id}):");
    for (from, to) in &transitions {
        println!("  {from:>8} -> {to}");
    }
    println!(
        "  events before the stop: {}, after the resume: {} (the earlier ones are a prefix)",
        before.len(),
        after.len()
    );
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_resume_is_accepted_from_error_too_because_the_table_has_two_rows_for_it() {
    let dir = TempDir::new("resume-from-error");
    // A stub that fails the network step: provisioning ends in `error` with a reason, which is the
    // second state the table resumes from.
    let state = with_stub(
        state_in(&dir, Config::default()),
        StubBackend::new(Duration::from_millis(1)).failing_at(Step::Network),
    );
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = created_id(&post_create(served.addr, "resume-from-error").await);
    wait_status(&state, &id, Status::Error).await;
    assert!(
        row(&state, &id).status_reason.is_some(),
        "an error has a reason"
    );

    let accepted = post_resume(served.addr, &id).await;
    assert_eq!(accepted.status, 202, "{}", accepted.body);
    let body: Value = serde_json::from_str(&accepted.body).expect("the answer is JSON");
    assert_eq!(body["status"], "starting", "{}", accepted.body);
    // The failure's reason is cleared by the resume, which is the only place it can be observed for an
    // `error` row this stub then fails again.
    assert_eq!(body["status_reason"], Value::Null, "{}", accepted.body);
    // This stub fails every time, so the session ends `error` again — which is honest: the resume ran
    // the provisioner, and the provisioner is what says the step still fails.
    wait_status(&state, &id, Status::Error).await;
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_resume_is_refused_with_the_states_own_code() {
    // `idle`: nothing to bring back.
    let idle = TempDir::new("resume-refused-idle");
    let idle_state = with_stub(state_in(&idle, Config::default()), fast_stub());
    let idle_served = Served::start(http::router(idle_state.clone()), GRACE).await;
    let idle_id = created_id(&post_create(idle_served.addr, "resume-refused-idle").await);
    wait_status(&idle_state, &idle_id, Status::Idle).await;
    assert_envelope(
        &post_resume(idle_served.addr, &idle_id).await,
        409,
        SESSION_IDLE,
    );

    idle_served.finish().await.expect("a clean shutdown");

    // `starting`: the slow stub leaves a create provisioning for a minute.
    let starting = TempDir::new("resume-refused-starting");
    let starting_state = state_in(&starting, Config::default());
    let starting_served = Served::start(http::router(starting_state.clone()), GRACE).await;
    let starting_id =
        created_id(&post_create(starting_served.addr, "resume-refused-starting").await);
    assert_envelope(
        &post_resume(starting_served.addr, &starting_id).await,
        409,
        SESSION_STARTING,
    );
    starting_served.finish().await.expect("a clean shutdown");

    // An id the table does not hold is a 404, not a state code.
    let unknown = TempDir::new("resume-refused-unknown");
    let unknown_state = state_in(&unknown, Config::default());
    let unknown_served = Served::start(http::router(unknown_state), GRACE).await;
    assert_envelope(
        &post_resume(unknown_served.addr, "0123456789abcdef").await,
        404,
        NOT_FOUND,
    );
    unknown_served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_resume_at_the_cap_stops_an_idle_session_and_answers_202() {
    let dir = TempDir::new("resume-at-cap");
    let config = Config {
        max_live_sessions: 1,
        ..Config::default()
    };
    let state = with_stub(state_in(&dir, config), fast_stub());
    let served = Served::start(http::router(state.clone()), GRACE).await;

    // One session, stopped: a stopped session is not live, so it does not count against the cap.
    let stopped_id = created_id(&post_create(served.addr, "resume-at-cap-stopped").await);
    wait_status(&state, &stopped_id, Status::Idle).await;
    drive(&state, &stopped_id, Trigger::IdleStop, Some("idle_stop")).await;

    // A second session takes the only slot.
    let live_id = created_id(&post_create(served.addr, "resume-at-cap-live").await);
    assert_ne!(live_id, stopped_id);
    wait_status(&state, &live_id, Status::Idle).await;

    // Resuming the stopped one asks for a slot the machine does not have, so the machine stops the idle session
    // holding it — the create's policy, one request over (ADR-0154) — and answers the resume it was asked for.
    let accepted = post_resume(served.addr, &stopped_id).await;
    assert_eq!(accepted.status, 202, "{}", accepted.body);
    let body: Value = serde_json::from_str(&accepted.body).expect("the answer is JSON");
    assert_eq!(body["status"], "starting", "{}", accepted.body);
    assert_eq!(body["id"], stopped_id.as_str());

    // The victim is `stopped` with the eviction's own reason by the time the 202 arrives: the row moves before the
    // container, so the slot is free without waiting for a stop (ADR-0020, ADR-0024).
    let victim = row(&state, &live_id);
    assert_eq!(victim.status, Status::Stopped);
    assert_eq!(victim.status_reason.as_deref(), Some("evicted"));
    assert!(
        victim.stopped_at.is_some(),
        "`stopped_at` moves with the state"
    );
    // The victim's own stream carries the transition, which is how an operator watching it learns what happened.
    wait_until("the eviction's event is committed", || {
        events(&state, &live_id).iter().any(|(_, kind, payload)| {
            kind == "session.status"
                && payload["from"] == "idle"
                && payload["to"] == "stopped"
                && payload["reason"] == "evicted"
        })
    })
    .await;

    // And the session the operator asked for is back, with the machine one live session — which is the cap.
    wait_status(&state, &stopped_id, Status::Idle).await;
    let resumed = row(&state, &stopped_id);
    assert_eq!(
        resumed.status_reason, None,
        "the resume cleared the stop's reason"
    );
    assert_eq!(
        row(&state, &live_id).status,
        Status::Stopped,
        "the victim came back as the resume's slot was taken"
    );
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_resume_at_the_cap_with_nothing_idle_is_refused_and_leaves_the_session_stopped() {
    let dir = TempDir::new("resume-at-cap-nothing-idle");
    let config = Config {
        max_live_sessions: 1,
        ..Config::default()
    };
    let state = with_stub(state_in(&dir, config), fast_stub());
    let served = Served::start(http::router(state.clone()), GRACE).await;

    let stopped_id = created_id(&post_create(served.addr, "resume-at-cap-stopped").await);
    wait_status(&state, &stopped_id, Status::Idle).await;
    drive(&state, &stopped_id, Trigger::IdleStop, Some("idle_stop")).await;

    // A session holding the only slot, mid-turn: live, and not evictable.
    let busy_id = created_id(&post_create(served.addr, "resume-at-cap-busy").await);
    wait_status(&state, &busy_id, Status::Idle).await;
    drive(&state, &busy_id, Trigger::Prompt, None).await;

    // So the resume is refused with the cap's own code and the sentence that says why nothing could be stopped — and
    // the row it was asked about is untouched, which is what "before the transition" buys (ADR-0022, ADR-0154).
    let refused = post_resume(served.addr, &stopped_id).await;
    assert_envelope(&refused, 409, CAP_REACHED);
    let body: Value = serde_json::from_str(&refused.body).expect("an envelope is JSON");
    assert!(
        body["message"]
            .as_str()
            .expect("the envelope has a sentence")
            .contains("idle"),
        "the refusal does not say why nothing could be evicted: {}",
        refused.body
    );
    assert_eq!(row(&state, &stopped_id).status, Status::Stopped);
    assert!(
        row(&state, &stopped_id).stopped_at.is_some(),
        "the refused resume cleared `stopped_at`, so the row moved"
    );
    assert_eq!(
        row(&state, &busy_id).status,
        Status::Running,
        "the refusal stopped a turn it could not take the slot of"
    );
    served.finish().await.expect("a clean shutdown");
}

#[test]
fn the_resume_route_is_recorded_mutating() {
    let app = http::App::new(
        http::router(state()),
        Guards::from_config(&Config::default()),
    );
    let resume = app
        .manifest()
        .iter()
        .find(|entry| entry.path == "/api/sessions/{id}/resume")
        .expect("the resume is registered");
    assert_eq!(resume.method, Method::POST);
    assert_eq!(resume.kind, RouteKind::Mutating);
}
