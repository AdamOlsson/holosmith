//! A session's terminal output is durable: what the terminal drew is recorded, and a pane that attaches later is
//! replayed it (ADR-0140).
//!
//! The bytes are the same script `web/test/terminal-replay.test.ts` feeds a headless emulator — a clear, a line of
//! text, a cursor move that overwrites its start in a colour — but the two are written separately rather than shared:
//! the node test's subject is the *screen* an emulator ends up showing, and this file's is that the server hands a
//! pane the terminal's bytes unchanged, in order, however late the pane arrives.
//!
//! Every test starts the real `App` on an ephemeral port and draws through the stub's **stand-in**, because a real pty
//! needs a container: the stand-in is the same `agent::StandIn` a stub session has and the same `agent::Terminal` a
//! launched agent's pane is written through, and its byte script is recorded by the real recorder.

use std::time::Duration;

use holosmith_controller::backend::StubBackend;
use holosmith_controller::config::Config;
use holosmith_controller::http;
use serde_json::Value;

mod support;
use support::{
    PATIENCE, Pane, PaneFrame, Response, Served, TempDir, fetch, request, state_in, with_stub,
};

const GRACE: Duration = Duration::from_secs(10);

/// `Config::default().control_origin`: the origin the default guards accept.
const ORIGIN: &str = "http://localhost:8080";

/// A valid create body, so a test can put one row in the table over the socket.
const BODY: &str = r#"{"project":"holosmith","model":"claude-sonnet-4.5","thinking":"high"}"#;

/// The script a terminal draws, chunk by chunk: a clear, a line, then a cursor-home that overwrites the line's start
/// in a colour. Three chunks, so a replay that folded them into one row and a replay that dropped the ordering are
/// both visible in what a pane receives.
fn drawn_script() -> Vec<&'static [u8]> {
    vec![b"\x1b[2Jfirst line\r\n", b"second ", b"line"]
}

/// One create with the headers the guards require (ADR-0010), answering its 202.
async fn create(addr: std::net::SocketAddr, key: &str) -> String {
    let text = format!(
        "POST /api/sessions HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {ORIGIN}\r\n\
         Content-Type: application/json\r\nX-Holosmith-Client: 1\r\n\
         Idempotency-Key: {key}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{BODY}",
        BODY.len()
    );
    let created: Response = request(addr, &text).await;
    assert_eq!(created.status, 202, "{}", created.body);
    let created: Value = serde_json::from_str(&created.body).expect("a create answers JSON");
    created["id"]
        .as_str()
        .expect("the create names an id")
        .to_string()
}

/// Wait until the session's provisioning has finished, which is when it has a terminal to attach to.
async fn wait_idle(addr: std::net::SocketAddr, id: &str) {
    let deadline = std::time::Instant::now() + PATIENCE;
    loop {
        let response = fetch(addr, &format!("/api/sessions/{id}")).await;
        assert_eq!(response.status, 200, "{}", response.body);
        let row: Value = serde_json::from_str(&response.body).expect("a row is JSON");
        if row["status"] == "idle" {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the session did not reach `idle` within {PATIENCE:?}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Everything a pane drew, in the order it arrived, stopping when the bytes end with `until`.
///
/// A pane's frames are read until the marker arrives rather than until a deadline: `Pane::next` refuses to wait on a
/// stream that has gone quiet, and a replay's last frame is followed by silence by design. The `{"seq": n}` frame
/// that names each message's bytes is read through rather than accumulated: this file's subject is the bytes.
async fn received_until(pane: &mut Pane, until: &[u8]) -> Vec<u8> {
    let mut received: Vec<u8> = Vec::new();
    while !received.ends_with(until) {
        match pane.next_drawn(PATIENCE).await {
            Some(PaneFrame::Binary(bytes)) => received.extend_from_slice(&bytes),
            other => panic!("the pane did not send the terminal's bytes: {other:?}"),
        }
    }
    received
}

#[tokio::test]
async fn a_pane_that_names_its_mark_resumes_there_instead_of_replaying() {
    // The return's fact, and what the seq frame is for: a pane that kept its emulator has drawn some of the record, so
    // the connection it opens asks for the rest (`?since=`) instead of for the table again (ADR-0180). The mark comes
    // from the wire — the highest seq the first pane was told about — because that is where a client's mark comes
    // from, and the assertion is the *order* of what the second pane is handed: the next thing the terminal draws,
    // before anything the record already holds.
    let dir = TempDir::new("terminal-replay-resume");
    let stub = StubBackend::new(Duration::from_millis(1)).with_terminals();
    let state = with_stub(state_in(&dir, Config::default()), stub.clone());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = create(served.addr, "terminal-replay-resume").await;
    wait_idle(served.addr, &id).await;
    let stand_in = stub
        .stand_in(&id)
        .expect("a session of this stub has a stand-in");

    let script = drawn_script();
    for chunk in &script {
        stand_in.draw(chunk).await;
    }

    // A pane with no `since` reads the record and is told which seq it reached: one page, its bytes and then its seq.
    let mut first = Pane::connect(served.addr, &id, Some(ORIGIN))
        .await
        .expect("the first pane opens");
    assert_eq!(received_until(&mut first, b"line").await, script.concat());
    let mark = match first.next(PATIENCE).await {
        Some(PaneFrame::Text(text)) => text,
        other => panic!("the page was not followed by the seq that names it: {other:?}"),
    };
    assert_eq!(
        mark,
        format!("{{\"seq\":{}}}", script.len()),
        "the page's seq is not the last row it carried"
    );
    // The pane goes, the emulator it drew into stays: what the connection it opens next asks for is the rest.
    drop(first);

    let mut second = Pane::connect_query(
        served.addr,
        &id,
        Some(ORIGIN),
        &format!("since={}", script.len()),
    )
    .await
    .expect("a pane that names its mark gets its handshake");
    assert_eq!(second.status, 101);
    stand_in.draw(b"next").await;
    assert_eq!(
        second.next(PATIENCE).await,
        Some(PaneFrame::Binary(b"next".to_vec())),
        "a pane that named its mark was handed the record again"
    );
    assert_eq!(
        second.next(PATIENCE).await,
        Some(PaneFrame::Text(format!("{{\"seq\":{}}}", script.len() + 1))),
        "the resumed pane was not told the seq of what it drew"
    );
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_pane_that_attaches_after_the_draw_receives_the_whole_record_in_order() {
    // The story's first fact: a session that printed before anybody opened the page is a session whose screen is
    // there when somebody does. The draw happens with no pane attached at all, so nothing about this can be the live
    // fan-out.
    let dir = TempDir::new("terminal-replay-after");
    let stub = StubBackend::new(Duration::from_millis(1)).with_terminals();
    let state = with_stub(state_in(&dir, Config::default()), stub.clone());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = create(served.addr, "terminal-replay-after").await;
    wait_idle(served.addr, &id).await;

    let stand_in = stub
        .stand_in(&id)
        .expect("a session of this stub has a stand-in");
    let script = drawn_script();
    for chunk in &script {
        stand_in.draw(chunk).await;
    }
    let drawn: Vec<u8> = script.concat();

    // The rows are the record, before any pane has opened: one row per chunk, seqs strictly increasing.
    let rows = state
        .recording
        .page(&id, 0, 100)
        .expect("the session's recording is readable");
    assert_eq!(rows.len(), script.len(), "a chunk was folded into a row");
    assert!(
        rows.windows(2).all(|pair| pair[0].seq < pair[1].seq),
        "the recorded seqs are not strictly increasing: {:?}",
        rows.iter().map(|chunk| chunk.seq).collect::<Vec<i64>>()
    );
    assert_eq!(
        rows.iter()
            .flat_map(|chunk| chunk.bytes.clone())
            .collect::<Vec<u8>>(),
        drawn,
        "the recording is not what the terminal drew"
    );

    let mut pane = Pane::connect(served.addr, &id, Some(ORIGIN))
        .await
        .expect("the handshake from the control origin is accepted");
    assert_eq!(pane.status, 101);
    // A chunk drawn now is the barrier: it can only arrive after the record, so a pane that received it has been
    // replayed everything and the concatenation below is the replay's answer and the live stream's together.
    stand_in.draw(b"!").await;
    let mut expected = drawn.clone();
    expected.extend_from_slice(b"!");
    assert_eq!(
        received_until(&mut pane, b"!").await,
        expected,
        "the pane's bytes are not the terminal's, in the order it drew them"
    );
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_second_pane_reads_the_same_screen_from_the_beginning() {
    // The reload's fact, and the one that makes replay a replay rather than a snapshot: a pane opened after more was
    // drawn reads the whole record from its first chunk, and the two panes' bytes are one stream.
    let dir = TempDir::new("terminal-replay-second");
    let stub = StubBackend::new(Duration::from_millis(1)).with_terminals();
    let state = with_stub(state_in(&dir, Config::default()), stub.clone());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = create(served.addr, "terminal-replay-second").await;
    wait_idle(served.addr, &id).await;
    let stand_in = stub
        .stand_in(&id)
        .expect("a session of this stub has a stand-in");

    let script = drawn_script();
    for chunk in &script {
        stand_in.draw(chunk).await;
    }

    let mut first = Pane::connect(served.addr, &id, Some(ORIGIN))
        .await
        .expect("the first pane opens");
    stand_in.draw(b"after the first pane").await;
    let one = received_until(&mut first, b"after the first pane").await;

    // A second connection to the same terminal, opened once the first has been shown everything: it starts at the
    // beginning, because the beginning is a table rather than a buffer.
    let mut second = Pane::connect(served.addr, &id, Some(ORIGIN))
        .await
        .expect("a second pane opens on the same session");
    stand_in.draw(b"after the second pane").await;
    let two = received_until(&mut second, b"after the second pane").await;

    assert_eq!(
        one,
        script
            .concat()
            .into_iter()
            .chain(b"after the first pane".iter().copied())
            .collect::<Vec<u8>>(),
        "the first pane's screen is not what the terminal drew"
    );
    // The record has grown by the first pane's live chunk by the time the second one opens, so "from the beginning"
    // means that chunk too: the second pane's screen is everything the terminal ever drew.
    assert_eq!(
        two,
        script
            .concat()
            .into_iter()
            .chain(b"after the first pane".iter().copied())
            .chain(b"after the second pane".iter().copied())
            .collect::<Vec<u8>>(),
        "a pane that attached later did not read the record from its first chunk"
    );
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_pane_that_attaches_after_the_end_reads_the_record_and_then_the_close() {
    // "The operator comes back tomorrow": the terminal is long gone, and the screen is still there to be read. The
    // close comes *after* the record — closing first would be the blank screen this change removes.
    let dir = TempDir::new("terminal-replay-ended");
    let stub = StubBackend::new(Duration::from_millis(1)).with_terminals();
    let state = with_stub(state_in(&dir, Config::default()), stub.clone());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = create(served.addr, "terminal-replay-ended").await;
    wait_idle(served.addr, &id).await;
    let stand_in = stub
        .stand_in(&id)
        .expect("a session of this stub has a stand-in");

    let script = drawn_script();
    for chunk in &script {
        stand_in.draw(chunk).await;
    }
    stand_in.end();

    let mut pane = Pane::connect(served.addr, &id, Some(ORIGIN))
        .await
        .expect("a pane on an ended terminal still gets its handshake");
    assert_eq!(pane.status, 101);
    let mut received: Vec<u8> = Vec::new();
    loop {
        match pane.next_drawn(PATIENCE).await {
            Some(PaneFrame::Binary(bytes)) => received.extend_from_slice(&bytes),
            Some(PaneFrame::Close { code, reason }) => {
                assert_eq!(code, Some(1000), "an ended terminal is a normal close");
                assert!(reason.contains("terminal"), "{reason}");
                break;
            }
            other => panic!("an ended terminal's pane sent something else: {other:?}"),
        }
    }
    assert_eq!(
        received,
        script.concat(),
        "the pane was closed before it had the whole record"
    );
    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_pane_attached_before_the_draw_receives_each_chunk_exactly_once() {
    // The dedupe's fact: a chunk published while a pane is attached is *also* a row, so the replay that caught up
    // before it and the live stream that delivered it overlap. A pane that received it twice would draw its screen
    // twice.
    let dir = TempDir::new("terminal-replay-live");
    let stub = StubBackend::new(Duration::from_millis(1)).with_terminals();
    let state = with_stub(state_in(&dir, Config::default()), stub.clone());
    let served = Served::start(http::router(state.clone()), GRACE).await;
    let id = create(served.addr, "terminal-replay-live").await;
    wait_idle(served.addr, &id).await;
    let stand_in = stub
        .stand_in(&id)
        .expect("a session of this stub has a stand-in");

    let mut pane = Pane::connect(served.addr, &id, Some(ORIGIN))
        .await
        .expect("the pane opens on a terminal that has drawn nothing");
    for chunk in drawn_script() {
        stand_in.draw(chunk).await;
    }
    assert_eq!(
        received_until(&mut pane, b"line").await,
        drawn_script().concat(),
        "a chunk was duplicated, dropped or reordered between the record and the live stream"
    );
    served.finish().await.expect("a clean shutdown");
}
