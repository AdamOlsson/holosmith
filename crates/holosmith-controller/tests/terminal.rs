//! The terminal's channel: one connection per pane, bytes both ways, a grid, and a session that survives a pane's end.
//!
//! Every test starts the real `App` on an ephemeral port and speaks HTTP/1.1 and WebSocket over a socket, so the
//! handshake, the frames and the envelope are the ones a browser gets. The pty is the stub backend's **stand-in**
//! (`StubBackend::with_terminals`), because a real one needs a container: what is measured here is the route, the
//! fan-out, the grid and the row, and the stand-in is the same `agent::Terminal` value a launched agent's pane is
//! written through — so the daemon-free half of ADR-0138 and the whole of ADR-0139's route are the half this binary
//! can prove on any host.
//!
//! Each test owns its `TempDir`, so nothing here shares a database file with another test (ADR-0009's same-process
//! "database is locked" trap).

use std::time::Duration;

use holosmith_controller::agent::{Grid, StandIn};
use holosmith_controller::backend::StubBackend;
use holosmith_controller::config::Config;
use holosmith_controller::http;
use holosmith_controller::http::MAX_MESSAGE;
use holosmith_controller::http::error::{
    BAD_HANDSHAKE, BAD_ORIGIN, BAD_QUERY, NO_TERMINAL, NOT_FOUND,
};
use serde_json::Value;

mod support;
use support::{
    PATIENCE, Pane, PaneFrame, Response, Served, TempDir, fetch, request, state_in, with_stub,
};

const GRACE: Duration = Duration::from_secs(10);

/// `Config::default().control_origin`: the origin the default guards accept.
const ORIGIN: &str = "http://localhost:8080";

/// An origin this machine does not answer, which is what a page on another host is.
const ELSEWHERE: &str = "http://elsewhere.example";

/// A valid create body, so a test can put one row in the table over the socket.
const BODY: &str = r#"{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}"#;

/// One create with the headers the guards require (ADR-0010), answering its 202.
async fn create(addr: std::net::SocketAddr, key: &str) -> String {
    let text = format!(
        "POST /api/sessions HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {ORIGIN}\r\n\
         Content-Type: application/json\r\nX-Holosmith-Client: 1\r\n\
         Idempotency-Key: {key}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{BODY}",
        BODY.len()
    );
    let created = request(addr, &text).await;
    assert_eq!(created.status, 202, "{}", created.body);
    let created: Value = serde_json::from_str(&created.body).expect("a create answers JSON");
    created["id"]
        .as_str()
        .expect("the create names an id")
        .to_string()
}

/// `GET /api/sessions/{id}`, as the row's own JSON.
async fn row(addr: std::net::SocketAddr, id: &str) -> Value {
    let response = fetch(addr, &format!("/api/sessions/{id}")).await;
    assert_eq!(response.status, 200, "{}", response.body);
    serde_json::from_str(&response.body).expect("a row is JSON")
}

/// Wait until `condition` holds, failing with `what` when it does not inside [`PATIENCE`].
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

/// Wait until the session's provisioning has finished, which is when it has a terminal to attach to.
async fn wait_idle(addr: std::net::SocketAddr, id: &str) {
    let deadline = std::time::Instant::now() + PATIENCE;
    while row(addr, id).await["status"] != "idle" {
        assert!(
            std::time::Instant::now() < deadline,
            "the session did not reach `idle` within {PATIENCE:?}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// The grid the terminal was given last, which is the one the pty would be drawing at.
///
/// The last and not the whole list, because what a session's grid *is* is its newest value: the list itself is
/// [`StandIn::resizes`]'s, and the test that counts frames reads all of it.
fn grid_now(stand_in: &StandIn) -> Option<Grid> {
    stand_in.resizes().last().copied()
}

/// A refusal that must be ADR-0008's envelope for `code`: status, content type and code, all three, because a
/// status-only assertion is how the wrong code ships.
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

#[tokio::test]
async fn the_bytes_a_pane_writes_are_the_terminals_and_its_drawing_arrives_in_order() {
    let dir = TempDir::new("terminal-both-ways");
    // A stub that finishes a step in a millisecond and gives every session a stand-in terminal, so a session is
    // attachable as soon as it is `idle`.
    let stub = StubBackend::new(Duration::from_millis(1)).with_terminals();
    let state = with_stub(state_in(&dir, Config::default()), stub.clone());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = create(served.addr, "terminal-both-ways").await;
    wait_idle(served.addr, &id).await;

    let mut pane = Pane::connect(served.addr, &id, Some(ORIGIN))
        .await
        .expect("the handshake from the control origin is accepted");
    assert_eq!(pane.status, 101);
    assert!(
        pane.header("sec-websocket-accept").is_some(),
        "a 101 carries the accept value: {:?}",
        pane.headers
    );
    let stand_in = stub
        .stand_in(&id)
        .expect("the pane attached to the session's stand-in terminal");

    // Every byte goes through, control sequences included — an arrow key and Ctrl-C here — in the order it was
    // typed. This is the widening the ADR records: no `parse_prompt`, and no byte the terminal cannot receive.
    let typed: &[u8] = b"ls -la\r\x1b[A\x03";
    pane.write(typed).await;
    wait_until("the terminal received every byte", || {
        stand_in.received() == typed
    })
    .await;

    // The other direction: what the terminal draws arrives on the same connection, in the order it drew it, as
    // binary messages rather than as text — and each one is followed by the seq frame that names it, which is where a
    // client's resume point comes from (ADR-0180).
    stand_in.draw(b"\x1b[2Jone").await;
    stand_in.draw(b" two").await;
    assert_eq!(
        pane.next(PATIENCE).await,
        Some(PaneFrame::Binary(b"\x1b[2Jone".to_vec())),
        "the first thing drawn did not arrive first, and as bytes"
    );
    assert_eq!(
        pane.next(PATIENCE).await,
        Some(PaneFrame::Text(r#"{"seq":1}"#.to_string())),
        "the chunk drawn was not named, so a pane has no seq to resume from"
    );
    assert_eq!(
        pane.next(PATIENCE).await,
        Some(PaneFrame::Binary(b" two".to_vec()))
    );
    assert_eq!(
        pane.next(PATIENCE).await,
        Some(PaneFrame::Text(r#"{"seq":2}"#.to_string())),
        "the second chunk's seq is not the session's second"
    );

    // The terminal's end is the pane's end, with a reason rather than a silent disconnect.
    stand_in.end();
    match pane.next_drawn(PATIENCE).await {
        Some(PaneFrame::Close { code, reason }) => {
            assert_eq!(code, Some(1000), "the terminal's end is a normal close");
            assert!(reason.contains("terminal"), "{reason}");
        }
        other => panic!("the pane was not closed when its terminal ended: {other:?}"),
    }
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_closed_pane_leaves_the_row_alone_and_a_second_pane_reaches_the_same_terminal() {
    let dir = TempDir::new("terminal-reload");
    // A stub that finishes a step in a millisecond and gives every session a stand-in terminal, so a session is
    // attachable as soon as it is `idle`.
    let stub = StubBackend::new(Duration::from_millis(1)).with_terminals();
    let state = with_stub(state_in(&dir, Config::default()), stub.clone());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = create(served.addr, "terminal-reload").await;
    wait_idle(served.addr, &id).await;
    let before = row(served.addr, &id).await;

    {
        let mut first = Pane::connect(served.addr, &id, Some(ORIGIN))
            .await
            .expect("the first pane opens");
        let stand_in = stub.stand_in(&id).expect("the first pane attached");
        first.write(b"first").await;
        wait_until("the first pane's bytes reached the terminal", || {
            stand_in.received() == b"first"
        })
        .await;
        assert_eq!(
            state.panes.count(&id),
            1,
            "an open pane is counted against its session"
        );
    }

    // The browser went away — a closed tab, a reload, a dropped connection. The count is released and nothing else
    // moved: the row is the same row, down to its column values.
    wait_until("the closed pane's count was released", || {
        state.panes.count(&id) == 0
    })
    .await;
    let after = row(served.addr, &id).await;
    assert_eq!(
        before, after,
        "a pane wrote the session's row: a reload must leave it alone"
    );

    // A reload opens a new pane on the *same* terminal, so typing continues where the operator left off.
    let mut second = Pane::connect(served.addr, &id, Some(ORIGIN))
        .await
        .expect("a second pane opens on the same session");
    let stand_in = stub
        .stand_in(&id)
        .expect("the second pane attached to the terminal the first one used");
    second.write(b"second").await;
    wait_until("the second pane's bytes reached the same terminal", || {
        stand_in.received() == b"firstsecond"
    })
    .await;
    assert_eq!(
        row(served.addr, &id).await,
        before,
        "the second pane moved the row too"
    );
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn the_grid_a_pane_reports_reaches_the_terminals_pty() {
    // One client is unconstrained: the grid its browser shows the terminal in is the session's, written through the
    // same `agent::Terminal` a launched agent's pane is written through. Nothing here names a number: the frame is the
    // browser's report, and the terminal's answer is the fact.
    let dir = TempDir::new("terminal-grid");
    let stub = StubBackend::new(Duration::from_millis(1)).with_terminals();
    let state = with_stub(state_in(&dir, Config::default()), stub.clone());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = create(served.addr, "terminal-grid").await;
    wait_idle(served.addr, &id).await;

    let mut pane = Pane::connect(served.addr, &id, Some(ORIGIN))
        .await
        .expect("the pane opens");
    let stand_in = stub.stand_in(&id).expect("the pane attached");
    assert_eq!(
        grid_now(&stand_in),
        None,
        "a pane that has not reported leaves the helper's default grid alone"
    );

    pane.text(r#"{"cols":132,"rows":43}"#).await;
    wait_until("the terminal was given the pane's grid", || {
        grid_now(&stand_in)
            == Some(Grid {
                cols: 132,
                rows: 43,
            })
    })
    .await;

    // A control frame is not a message that ends anything: the same pane still types, and it is still counted.
    pane.write(b"ls\r").await;
    wait_until("the pane still reaches the terminal", || {
        stand_in.received() == b"ls\r"
    })
    .await;
    assert_eq!(state.panes.count(&id), 1);
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn the_smallest_pane_wins_in_each_dimension_and_gives_the_grid_back_when_it_leaves() {
    // Two clients on one terminal, which ADR-0135 D3 calls the normal case: the phone and the laptop. The minimum is
    // taken per dimension, so neither pane's own pair is the answer, and the pane that reported the *larger* grid is
    // the one that has to draw at the smaller — which is the letterbox a laptop beside a phone shows.
    let dir = TempDir::new("terminal-two-panes");
    let stub = StubBackend::new(Duration::from_millis(1)).with_terminals();
    let state = with_stub(state_in(&dir, Config::default()), stub.clone());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = create(served.addr, "terminal-two-panes").await;
    wait_idle(served.addr, &id).await;

    let mut phone = Pane::connect(served.addr, &id, Some(ORIGIN))
        .await
        .expect("the phone's pane opens");
    let stand_in = stub.stand_in(&id).expect("the phone attached");
    phone.text(r#"{"cols":40,"rows":80}"#).await;
    wait_until("the phone's own grid reached the terminal", || {
        grid_now(&stand_in) == Some(Grid { cols: 40, rows: 80 })
    })
    .await;

    let mut laptop = Pane::connect(served.addr, &id, Some(ORIGIN))
        .await
        .expect("the laptop's pane opens on the same terminal");
    laptop.text(r#"{"cols":200,"rows":50}"#).await;
    wait_until(
        "both panes draw at the smaller columns and the smaller rows",
        || grid_now(&stand_in) == Some(Grid { cols: 40, rows: 50 }),
    )
    .await;
    assert_eq!(state.panes.count(&id), 2);

    // The phone is closed. Its report goes with it, so the pane still attached is unconstrained again — the grid the
    // laptop reported, rather than the width it was letterboxed to while the phone was there.
    drop(phone);
    wait_until("the closed pane's count was released", || {
        state.panes.count(&id) == 1
    })
    .await;
    wait_until("the laptop got its own grid back", || {
        grid_now(&stand_in)
            == Some(Grid {
                cols: 200,
                rows: 50,
            })
    })
    .await;

    // Nothing above moved the row: the grid is the panes' and the session's is the terminal's, not either pane's.
    assert_eq!(row(served.addr, &id).await["status"], "idle");
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_report_that_changes_nothing_is_not_a_frame_at_the_terminal() {
    // A window drag is not fifty frames, and the browser's half of that rule is not this tree's: what the server owes
    // a chatty client is that the repeat costs nothing at the pty. The repeated report is followed by a different one,
    // which is the barrier proving the repeat was *processed* rather than still in flight on the socket.
    let dir = TempDir::new("terminal-chatty");
    let stub = StubBackend::new(Duration::from_millis(1)).with_terminals();
    let state = with_stub(state_in(&dir, Config::default()), stub.clone());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = create(served.addr, "terminal-chatty").await;
    wait_idle(served.addr, &id).await;

    let mut pane = Pane::connect(served.addr, &id, Some(ORIGIN))
        .await
        .expect("the pane opens");
    let stand_in = stub.stand_in(&id).expect("the pane attached");
    let settled = Grid { cols: 80, rows: 24 };
    pane.text(r#"{"cols":80,"rows":24}"#).await;
    wait_until("the first report reached the terminal", || {
        grid_now(&stand_in) == Some(settled)
    })
    .await;

    pane.text(r#"{"cols":80,"rows":24}"#).await;
    let moved = Grid { cols: 90, rows: 25 };
    pane.text(r#"{"cols":90,"rows":25}"#).await;
    wait_until("the new grid reached the terminal", || {
        grid_now(&stand_in) == Some(moved)
    })
    .await;
    assert_eq!(
        stand_in.resizes(),
        vec![settled, moved],
        "the report naming the grid the terminal already had was written"
    );
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_hidden_tabs_zero_is_not_a_size_and_the_pane_stays_open() {
    // A backgrounded browser reports zero dimensions. Nothing is written — a pty set to `0 0` is a screen drawn into a
    // black hole — and the pane is not closed either, because the tab comes back: a zero is a report that says nothing
    // rather than a frame this channel refuses.
    let dir = TempDir::new("terminal-hidden");
    let stub = StubBackend::new(Duration::from_millis(1)).with_terminals();
    let state = with_stub(state_in(&dir, Config::default()), stub.clone());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = create(served.addr, "terminal-hidden").await;
    wait_idle(served.addr, &id).await;

    let mut pane = Pane::connect(served.addr, &id, Some(ORIGIN))
        .await
        .expect("the pane opens");
    let stand_in = stub.stand_in(&id).expect("the pane attached");
    pane.text(r#"{"cols":0,"rows":0}"#).await;
    // The grid after it is the barrier: it can only arrive if the zero was read and skipped, and it is the only grid
    // the terminal is ever given.
    let wanted = Grid {
        cols: 100,
        rows: 30,
    };
    pane.text(r#"{"cols":100,"rows":30}"#).await;
    wait_until("the grid after the zero reached the terminal", || {
        grid_now(&stand_in) == Some(wanted)
    })
    .await;
    assert_eq!(
        stand_in.resizes(),
        vec![wanted],
        "a zero became a size, or the pane sent nothing after it"
    );
    assert_eq!(state.panes.count(&id), 1, "a zero closed the pane");
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_pane_is_refused_for_an_unknown_session_and_for_another_origin() {
    let dir = TempDir::new("terminal-refusals");
    // A stub that finishes a step in a millisecond and gives every session a stand-in terminal, so a session is
    // attachable as soon as it is `idle`.
    let stub = StubBackend::new(Duration::from_millis(1)).with_terminals();
    let state = with_stub(state_in(&dir, Config::default()), stub.clone());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = create(served.addr, "terminal-refusals").await;
    wait_idle(served.addr, &id).await;

    let refusal = Pane::connect(served.addr, "0000000000000000", Some(ORIGIN))
        .await
        .expect_err("a session the table does not hold has no terminal");
    assert_envelope(&refusal, 404, NOT_FOUND);

    // A WebSocket is not protected by CORS and a browser cannot put the client header on a handshake, so the origin
    // is the check — and it is asked before the row, so a foreign page learns nothing about this machine.
    for origin in [Some(ELSEWHERE), None] {
        let refusal = Pane::connect(served.addr, &id, origin)
            .await
            .expect_err("a handshake from another origin is refused");
        assert_envelope(&refusal, 403, BAD_ORIGIN);
    }
    // The pair to that assertion: the accepted origin is not refused, so the two lines above measured the origin
    // rather than a handshake that never worked.
    let mut accepted = Pane::connect(served.addr, &id, Some(ORIGIN))
        .await
        .expect("the control origin's handshake is accepted");
    assert_eq!(accepted.status, 101);

    // A plain `GET` on the same path is not a handshake, and it is answered in the envelope rather than in axum's
    // plain text.
    let plain = fetch(served.addr, &format!("/api/sessions/{id}/terminal")).await;
    assert_envelope(&plain, 400, BAD_HANDSHAKE);

    // A text message that is not this channel's one control frame is refused with one sentence: the frame says the
    // grid as `{"cols": …, "rows": …}`, and a stream of keystrokes must never be read as one, nor a frame guessed out
    // of a shape this protocol does not have.
    accepted.text("{\"resize\":80}").await;
    match accepted.next_drawn(PATIENCE).await {
        Some(PaneFrame::Close { code, reason }) => {
            assert_eq!(code, Some(1003), "a text message is an unsupported message");
            assert!(
                reason.contains("cols") && reason.contains("rows"),
                "the refusal has to say what a text message may be: {reason}"
            );
        }
        other => panic!("a text message was not refused: {other:?}"),
    }

    // A message over the bound ends the pane instead of being buffered. What the client sees is the transport's
    // `1009` close when it is still reading that socket cleanly and a reset when it is not — the same fact either
    // way, which is why `ended` reads both (`tests/support`). The session is untouched, so a reconnect is legal even
    // after this.
    let mut over = Pane::connect(served.addr, &id, Some(ORIGIN))
        .await
        .expect("a fresh pane opens to be closed by its own message");
    over.write(&vec![b'x'; MAX_MESSAGE + 1]).await;
    assert!(
        over.ended(PATIENCE).await,
        "a message over {MAX_MESSAGE} bytes did not end the pane"
    );
    wait_until("the ended pane released its count", || {
        state.panes.count(&id) == 0
    })
    .await;
    assert!(
        row(served.addr, &id).await["status"] == "idle",
        "a pane's ending moved the session"
    );
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_resume_point_this_api_cannot_read_is_a_refusal_and_not_a_replay() {
    // `?since=` is what a pane that has drawn some of the record asks for the rest with, so a spelling the route cannot
    // read is refused rather than answered from the first chunk: replaying is the fallback that always works, and it
    // is exactly the cost the parameter exists to remove (ADR-0180). The accepted spelling is the pair to the three
    // refusals — an accepted `since=0` is the record from its first page — so a route that refused every query would
    // not pass this.
    let dir = TempDir::new("terminal-query");
    let stub = StubBackend::new(Duration::from_millis(1)).with_terminals();
    let state = with_stub(state_in(&dir, Config::default()), stub.clone());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = create(served.addr, "terminal-query").await;
    wait_idle(served.addr, &id).await;

    for query in ["since=later", "since=-1", "since=", "before=12"] {
        let refusal = Pane::connect_query(served.addr, &id, Some(ORIGIN), query)
            .await
            .expect_err("a query this route cannot read refuses the handshake");
        assert_envelope(&refusal, 422, BAD_QUERY);
    }
    assert_eq!(
        state.panes.count(&id),
        0,
        "a refused pane registered nothing"
    );

    let accepted = Pane::connect_query(served.addr, &id, Some(ORIGIN), "since=0")
        .await
        .expect("a pane resuming from the first row is a pane the route accepts");
    assert_eq!(accepted.status, 101);
    assert_eq!(state.panes.count(&id), 1);
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_pane_opened_after_the_terminal_ended_is_closed_rather_than_left_waiting() {
    // The race the route cannot close: `SessionBackend::terminal` answers a handle and the terminal ends before the
    // pane's subscription exists, so the broadcast — which starts at the tail — has nothing to replay. What closes
    // the pane is the terminal's end signal. Without it this connection is answered `101` and then waits on a socket
    // nothing will ever speak on, which is the one thing a pane exists to make impossible.
    let dir = TempDir::new("terminal-ended");
    // A stub that finishes a step in a millisecond and gives every session a stand-in terminal, so a session is
    // attachable as soon as it is `idle`.
    let stub = StubBackend::new(Duration::from_millis(1)).with_terminals();
    let state = with_stub(state_in(&dir, Config::default()), stub.clone());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = create(served.addr, "terminal-ended").await;
    wait_idle(served.addr, &id).await;

    // A stand-in is made on the first ask, and this pane's handshake is one, so it is also the test's positive
    // control: a pane that subscribed *before* the end is told by the terminal's own message.
    let mut early = Pane::connect(served.addr, &id, Some(ORIGIN))
        .await
        .expect("the first pane opens");
    let stand_in = stub.stand_in(&id).expect("the first pane attached");
    stand_in.end();
    match early.next_drawn(PATIENCE).await {
        Some(PaneFrame::Close { code, .. }) => {
            assert_eq!(code, Some(1000), "the terminal's end is a normal close")
        }
        other => panic!("the pane attached before the end was not closed: {other:?}"),
    }
    wait_until("the first pane's count was released", || {
        state.panes.count(&id) == 0
    })
    .await;

    // The pane that lost the race: the handshake is accepted, because the backend still answers a handle, and the
    // connection is then closed rather than held.
    let mut late = Pane::connect(served.addr, &id, Some(ORIGIN))
        .await
        .expect("a pane on an ended terminal still gets its handshake");
    assert_eq!(late.status, 101);
    match late.next_drawn(PATIENCE).await {
        Some(PaneFrame::Close { code, reason }) => {
            assert_eq!(code, Some(1000), "an ended terminal is a normal close");
            assert!(reason.contains("terminal"), "{reason}");
        }
        other => panic!("a pane opened after the terminal ended was not closed: {other:?}"),
    }
    wait_until("the late pane's count was released", || {
        state.panes.count(&id) == 0
    })
    .await;
    assert_eq!(
        row(served.addr, &id).await["status"],
        "idle",
        "a pane's ending moved the session"
    );
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_session_with_no_terminal_answers_the_one_new_code() {
    // The stub this state was built with has no stand-in terminals, which is the production stub: a session there has
    // no pty, so there is nothing to attach to and the answer is the envelope rather than a connection that would say
    // nothing. A Docker session is the other case: it answers a pane for as long as this process holds its launch,
    // whether or not the terminal is still drawing — a stopped or exited one replays its record and then closes
    // (ADR-0140) — so `no_terminal` is the session this process has no launch for at all: one whose create failed
    // before its container step, or one a restart forgot.
    let dir = TempDir::new("terminal-none");
    let state = state_in(&dir, Config::default());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = create(served.addr, "terminal-none").await;

    let refusal = Pane::connect(served.addr, &id, Some(ORIGIN))
        .await
        .expect_err("a session with no terminal has no pane");
    assert_envelope(&refusal, 409, NO_TERMINAL);
    assert_eq!(
        state.panes.count(&id),
        0,
        "a refused pane registered nothing"
    );
    served.finish().await.expect("a clean shutdown");
}
