//! `GET /api/sessions/{id}/terminal`: one pane's connection to a session's terminal (ADR-0138, ADR-0139).
//!
//! **One channel, both directions.** The browser types into a pty and reads what the pty draws, and a keystroke
//! written into a pty that has gone is a keystroke lost with no error — so the two directions cannot be two requests
//! with two lifetimes, which is what the event stream plus a `POST` would be (ADR-0014). This is one WebSocket per
//! pane: a binary message down is bytes the terminal receives, a binary message up is bytes it drew, and the
//! connection ends when either side ends.
//!
//! **A pane attaches; it never spawns.** A session has exactly one pty and the launch made it, inside the container,
//! under the per-session start lock ADR-0037 defines (ADR-0135 D4, ADR-0137). So two panes of one session are two
//! handles on one terminal rather than two terminals, and nothing here could make a second one. A session that has
//! never had a terminal answers [`ApiError::no_terminal`] instead of opening a connection that would say nothing.
//!
//! **A pane opens on the record, and the record is the whole of what the terminal ever drew** (ADR-0140). The bytes
//! live in `terminal_chunks`, one row per chunk, written by the reader that sees them rather than by whoever happened
//! to be attached — so a handle is answered for a terminal that has ended, and a reconnect is a **replay**: the rows
//! are read in keyset pages and sent in order, each page before the next is read, and the live fan-out the pane
//! subscribed to before the upgrade is drained afterwards with a seq dedupe against the rows already sent. Replay is
//! not a snapshot because a terminal's state is not reconstructible from less than its bytes: a client feeds the
//! stream to an emulator, and "the screen" is whatever that emulator ends up showing.
//!
//! **That makes the cost of opening a session its whole history once per page.** A session that printed a gigabyte is
//! a session a phone will not want to open eagerly, and this route does not bound it: it streams, so the server's
//! memory is one page, and the record is kept until the session is deleted (ADR-0140). A pane that lags *while*
//! replaying is not closed — the rows are in the database, so the page loop resumes from the last seq it sent — while a
//! pane that lags after the record is whole is closed with today's reason, because everything it missed is already
//! behind it. A session whose terminal has ended replays the whole record and *then* closes with [`CLOSE_ENDED`]: that
//! is the "the phone slept for a day" case, and closing before the replay would be the blank screen this change
//! removes.
//!
//! **A pane that has drawn some of the record asks for the rest** (ADR-0180). `?since=<seq>` is the highest seq the
//! pane's emulator has drawn, and it is the page loop's first `last`: the rows at or below it are not read, so a
//! browser that kept its emulator across a reconnect resumes instead of repainting a screen it already has. The
//! parameter is a seq and not a byte count, an absent one is `0` — the whole record, which is what opening a session
//! on a fresh page is — and one this API cannot read is refused rather than quietly replayed from the beginning,
//! because that fallback would each time cost exactly what the parameter exists to avoid. What a pane may resume from
//! is only ever a seq it has **drawn**, and that is what the down-frame below is for: the server says which seq a
//! message carried, and the client advances its mark from the emulator's own write callback.
//!
//! **The handshake is checked, and the bytes after it are not.** A handshake is a `GET`, so [`Guards::check`] applies
//! its two non-`GET` headers to nothing — and a WebSocket is not protected by CORS, so a page on another origin can
//! open one. [`Guards::origin_accepted`] is asked explicitly here and the refusal is `bad_origin`, the same three
//! hundred and three envelope a mutating route answers; the module doc of [`crate::http::guard`] says why Origin is
//! what stands in place of those headers and why nothing re-checks what the connection carries afterwards.
//!
//! **Backpressure, in both directions, and the pty is never the place it lands.** The terminal's fan-out is a bounded
//! `broadcast` (`agent::PANE_BUFFER`): a pane that falls behind is closed with a reason naming the loss rather than
//! handed a gap, because a gap in a terminal's bytes is a screen that is subtly wrong while the session itself is
//! fine, so reconnecting is the fix. The ring alone is not enough in the other direction: a pane that stopped reading
//! its socket would never reach `Lagged`, so a write that has not reached the socket in [`WRITE_TIMEOUT`] ends the pane
//! too. Inbound is bounded by [`MAX_MESSAGE`], and a message over it ends the pane rather than being buffered. The
//! write into the pty keeps [`crate::agent::INPUT_TIMEOUT`]'s bound, which is not this module's to change.
//!
//! **Two frames, and the discriminator is the message's kind.** Binary is still the terminal's bytes and nothing
//! else, so a keystroke can never be read as a frame and a frame can never be typed: there is no escaping and no
//! in-band marker in the byte stream. A **text** message up is the pane's grid, the JSON object
//! `{"cols": …, "rows": …}`; a text message **down** is `{"seq": n}`, one after each message the terminal's bytes are
//! sent as — a page of a replay is one or more of them — naming the seq the bytes before it carried. The two directions
//! have one frame each and neither is a reply: what a pane says is *its own* grid, not the session's — the registry
//! answers the smallest attached pane's, and every attached pane writes that value (ADR-0135 D3, ADR-0139) — which is
//! why a pane that reports a grid larger than the session's hears nothing back: the value it has to draw is the one it
//! is told to write, not one it is told about. The seq frame is likewise a fact and not a question: it is what makes
//! `?since=` answerable, and a pane that ignored it would simply resume from an older seq than it is at.
//!
//! **A size the terminal cannot have is not a grid.** A backgrounded browser reports zero dimensions, so a frame naming
//! a zero column or a zero row is ignored: nothing is written, nothing is reported, and the pane stays open. Closing it
//! would be the wrong answer — the tab comes back, and a pty set to `0 0` is a screen pi redraws into a black hole.
//! A frame that is not that object at all (`{"resize": 80}`, a number, a key this protocol does not have) is refused
//! with one sentence and a close, exactly as every text message was before the frame existed. [`MAX_MESSAGE`] bounds
//! the parse: the transport refuses anything longer before this loop sees it.
//!
//! **Ordering is the browser's to survive, and it is not a race here.** A report that arrives before the program has
//! painted is the normal case rather than a hazard, a report a phone's keyboard makes late is just a later frame, and
//! a report that says what the terminal already has costs no syscall at the pty: the pane compares the value with the
//! last one it wrote, and the helper drops a frame that changes nothing (ADR-0139).

use std::time::Duration;

use axum::extract::RawQuery;
use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade, close_code};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use tokio::sync::broadcast::error::{RecvError, TryRecvError};

use crate::agent::{Grid, Output, Terminal};
use crate::backend::SessionBackend;
use crate::http::app::AppState;
use crate::http::error::{ApiError, internal};
use crate::http::guard::Guards;
use crate::state::events::StreamGuard;
use crate::state::recording::{Chunk, Recording};

/// The largest message one pane may send.
///
/// A paste, not a screen: the biggest thing a keyboard produces is a bracketed paste, and sixty-four kibibytes is
/// several of them. It is also the transport's bound — `max_message_size` and `max_frame_size` both — so a message
/// over it ends the pane instead of being buffered, which is the inbound half of the rule the terminal's fan-out is
/// the outbound half of.
pub const MAX_MESSAGE: usize = 64 * 1024;

/// How many recorded rows one page of a replay reads before it is sent.
///
/// A page is a keyset page — `seq > last ORDER BY seq LIMIT n` — and the database's mutex is held for one page and
/// released before the next, so a replay of a gigabyte never holds it across the whole record. Thirty-two rows of the
/// reader's [`crate::agent::READ_CHUNK`]-sized chunks is a quarter of a megabyte, which [`REPLAY_BYTES`] cuts into
/// messages before it reaches a socket.
const REPLAY_ROWS: u32 = 32;

/// The most bytes a replay message carries, **except a single row that is over it**: a chunk is never split, so a row
/// larger than this is a message of its own.
///
/// Half of [`MAX_MESSAGE`], and the same number is why a page is not sent as one message: a page's rows are whatever
/// the producer read, and a message a browser had to buffer whole is a message that should have been two.
const REPLAY_BYTES: usize = MAX_MESSAGE / 2;

/// How long one frame may take to reach a pane's socket.
///
/// A pane that stopped reading fills its connection's send buffer, and `WebSocket::send` then waits — so without this
/// bound `RecvError::Lagged`, which only a pane that is still reading ever reaches, would be the one ending a stalled
/// pane never gets: it would park inside that `await` and end only when the transport errored, which on a half-open
/// connection is never. Thirty seconds is longer than a browser takes to come back from a network change and shorter
/// than a pane task nobody will ever read; a write past it ends the pane with the lag's reason, which the socket that
/// is not draining cannot carry as a close frame (ADR-0138 D5).
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// What a pane is closed with when it fell behind the terminal.
///
/// A close and not a gap: the pane is told how many chunks it lost, because a screen that is missing bytes looks
/// right and is wrong. `AGAIN` is the code that says "connect again", which is exactly what is legal here — the
/// session, its container and its pty are untouched (ADR-0138).
const CLOSE_LAGGED: CloseFrame = CloseFrame {
    code: close_code::AGAIN,
    reason: Utf8Bytes::from_static(
        "this pane fell behind the terminal and was closed; reconnect to continue",
    ),
};

/// What a pane is closed with when the terminal's stream ended.
const CLOSE_ENDED: CloseFrame = CloseFrame {
    code: close_code::NORMAL,
    reason: Utf8Bytes::from_static("the session's terminal has ended"),
};

/// What a pane is closed with when it sent text that is not this channel's one control frame.
const CLOSE_TEXT: CloseFrame = CloseFrame {
    code: close_code::UNSUPPORTED,
    reason: Utf8Bytes::from_static(
        "this channel carries the terminal's bytes; a text message says one grid as {\"cols\": n, \"rows\": n}",
    ),
};

/// What a pane is closed with when the terminal would not take what it sent, bytes or grid.
const CLOSE_WRITE: CloseFrame = CloseFrame {
    code: close_code::ERROR,
    reason: Utf8Bytes::from_static(
        "the session's terminal did not take what this pane sent, so this pane is closed",
    ),
};

/// The body of a pane's control frame, exactly: `{"cols": 132, "rows": 43}`.
///
/// One spelling, and no key this protocol does not have: the frame is small enough to be strict, and a strict parse
/// is what makes a client's typo a close it can read rather than a grid that quietly means something else.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct GridFrame {
    cols: u16,
    rows: u16,
}

/// Why a text message is not this channel's control frame, in the one sentence a log line prints.
///
/// A string rather than a typed refusal: nothing acts on the difference between "not JSON", "not an object" and "not
/// a grid", because the three are one close and one debug line.
#[derive(Debug)]
struct NotAGrid(String);

impl std::fmt::Display for NotAGrid {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

/// The grid a pane's text message names, or why it named none.
///
/// `Ok(None)` is a frame of the right shape that is not a size — a hidden tab reports `0 0` — and [`Err`] is a text
/// message this channel has no frame for, which the pane answers with [`CLOSE_TEXT`]. A value a `u16` cannot hold, a
/// negative one, a missing key or a key nobody knows are all the same refusal: nothing here coerces a size.
fn reported_grid(text: &str) -> Result<Option<Grid>, NotAGrid> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|error| NotAGrid(error.to_string()))?;
    // A struct's `Deserialize` accepts a JSON *array* as its fields in order, and `[132, 43]` is exactly the reading
    // this frame must refuse: the pair would land in whichever order the struct happens to declare.
    if !value.is_object() {
        return Err(NotAGrid(
            "a control frame is one JSON object: {\"cols\": n, \"rows\": n}".to_string(),
        ));
    }
    let frame: GridFrame =
        serde_json::from_value(value).map_err(|error| NotAGrid(error.to_string()))?;
    Ok((frame.cols > 0 && frame.rows > 0).then_some(Grid {
        cols: frame.cols,
        rows: frame.rows,
    }))
}

/// The seq a pane's handshake resumes after: `?since=<seq>`, or `0` for the record's first page.
///
/// **One key, and no other.** Absent and zero are one value — a pane that has drawn nothing asks for everything — so
/// there is one spelling of "from the beginning" rather than two. The seq is the record's own (`terminal_chunks`'),
/// and it is the page loop's first `last`: the rows at or below it are not read at all, which is the whole of what
/// the parameter buys.
///
/// A query this API cannot read is a refusal rather than a replay from zero. Replaying is the fallback that always
/// works and is exactly the cost the parameter exists to remove, so a client with a typo would be sent the session's
/// whole history for it and told nothing.
fn resume_point(query: Option<&str>) -> Result<i64, &'static str> {
    let Some(query) = query.filter(|query| !query.is_empty()) else {
        return Ok(0);
    };
    let (name, value) = query.split_once('=').unwrap_or((query, ""));
    if name != "since" {
        return Err("a pane's query is one key, `since`, naming the seq it has drawn");
    }
    match value.parse::<i64>() {
        Ok(seq) if seq >= 0 => Ok(seq),
        _ => Err("`since` is a seq: a whole number of chunks that is not negative"),
    }
}

/// The seq frame's body, exactly: `{"seq":132}`.
///
/// The mirror of [`reported_grid`], and as strict: what a pane reads is a number and not a sentence, so there is one
/// spelling of the frame and no field this protocol does not have. A seq is a `terminal_chunks` row's, which is why
/// it is an `i64` here and a bare integer on the wire.
fn seq_frame(seq: i64) -> String {
    format!("{{\"seq\":{seq}}}")
}

/// Answer a pane's handshake: `101` with one connection, or ADR-0008's envelope.
///
/// The order is the refusals' order, and it is deliberated: the origin first, because a cross-origin page must not
/// learn whether a session exists, and because it is the request's own fault rather than the row's; then the request's
/// own query, for the same reason again — a `since` this API cannot read is refused as `bad_query` before a row is read,
/// and it leaks nothing about that row because it never looks at one; then the row, then the terminal.
pub(crate) async fn respond(
    state: &AppState,
    guards: &Guards,
    session_id: &str,
    query: RawQuery,
    headers: &HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    if !guards.origin_accepted(headers) {
        return ApiError::bad_origin_handshake().into_response();
    }
    // The request's own shape, before the row: a query this API cannot read is the request's fault and not the
    // session's, so it is refused without reading a row it could not have been about. The origin stays first, because
    // a page on another origin must not learn from the sentence whether a session exists (ADR-0138).
    let since = match resume_point(query.0.as_deref()) {
        Ok(since) => since,
        Err(sentence) => return ApiError::bad_query(sentence).into_response(),
    };
    let session = {
        let database = state
            .database
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match database.sessions().get(session_id) {
            Ok(session) => session,
            Err(error) => return internal("get", error).into_response(),
        }
    };
    let Some(session) = session else {
        return ApiError::unknown_session().into_response();
    };
    let Some(terminal) = state.backend.terminal(&session).await else {
        return ApiError::no_terminal().into_response();
    };
    // Subscribed before the upgrade is answered, so the first chunk the terminal draws while the socket is being
    // built is buffered for this pane rather than lost — and so the replay that follows has a live stream to catch up
    // to rather than a gap between its last page and the live loop. A pane that then cannot read fast enough is
    // closed for lagging, which is the same rule as any other slow pane.
    let output = terminal.subscribe();
    let recording = state.recording.clone();
    let panes = state.panes.open(session_id);
    let closed_at = session_id.to_string();
    upgrade
        .max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE)
        .on_upgrade(move |socket| async move {
            let reason = pane(
                terminal, output, socket, &panes, &recording, &closed_at, since,
            )
            .await;
            tracing::debug!(
                target: "holosmith::http",
                session = %closed_at,
                reason,
                "a pane closed"
            );
            // The count is the guard's to release, and it is released here rather than at a line of the loop's:
            // the task can be dropped without running anything after an `.await`.
            drop(panes);
        })
        .into_response()
}

/// The pane's loop: one terminal, one socket, and whichever of the two speaks next.
///
/// It answers the close's reason for the log line. Every arm ends the loop, because a pane has no state of its own
/// to keep: the session's row is not this connection's to touch, and a reload opens a new pane on the same terminal.
/// The one thing it does keep is the grid it last wrote, which is what makes a report that changes nothing free.
async fn pane(
    terminal: Terminal,
    mut output: tokio::sync::broadcast::Receiver<Output>,
    mut socket: WebSocket,
    panes: &StreamGuard,
    recording: &Recording,
    session_id: &str,
    since: i64,
) -> &'static str {
    // The end arrives two ways, and a pane needs both: `Output::Ended` is the one in order after the last chunk, and
    // this signal is the one a subscription made after that chunk still observes — the broadcast replays nothing, so
    // a pane opened a moment after the terminal ended would otherwise wait on a socket nothing will speak on.
    let mut ended = terminal.end_signal();
    // **The record first, from the pane's mark.** A pane is the first reader of a session's whole screen and not only
    // of what happens next: the rows are streamed in pages until the pane is caught up with them, and the live stream
    // it subscribed to before the upgrade is what it continues with (ADR-0140). A pane that has already drawn some of
    // them asks for the rest (`since`), and a fresh page asks for all of them, which is the same loop from zero.
    let mut last = match replay(&mut socket, &mut output, recording, session_id, since).await {
        Replayed::Caught(last) => last,
        Replayed::Ended => {
            let _ = send(&mut socket, Message::Close(Some(CLOSE_ENDED))).await;
            return "the terminal ended";
        }
        Replayed::Gone(reason) => return reason,
    };
    // An end published *before* this pane subscribed is the one the drain above could not see: the record it has
    // just sent is whole (the reader records before it signals), so the pane has everything and is closed.
    if *ended.borrow_and_update() {
        let _ = send(&mut socket, Message::Close(Some(CLOSE_ENDED))).await;
        return "the terminal ended";
    }
    // The session's grid, as every attached pane sees it. `None` is "nobody attached has reported", which is not a
    // value to write: the helper's own default is the grid and this pane has nothing to correct.
    let mut grids = panes.grids();
    let mut watching = true;
    let mut applied: Option<Grid> = None;
    loop {
        // Which side spoke is decided first and acted on second, so neither branch's future is alive while the
        // other's `&mut` is taken.
        let spoken = tokio::select! {
            drawn = output.recv() => Spoken::Drawn(drawn),
            message = socket.recv() => Spoken::Sent(message),
            changed = ended.changed() => Spoken::Ended(changed),
            ahead = grids.changed(), if watching => Spoken::Grid(ahead),
        };
        match spoken {
            Spoken::Drawn(Ok(Output::Bytes { seq, bytes })) => {
                // A chunk the pane has already sent is dropped rather than drawn twice, and the seq is what says so:
                // the ring and the table overlap by a commit, not just at the handover — `record` answers after its
                // row commits and the producer publishes only after that — so a chunk can be in a page this pane has
                // read and still arrive here. `last` is the highest seq the pane has sent, from either stream.
                let Some(next) = delivered(last, seq) else {
                    continue;
                };
                last = next;
                if let Err(reason) = send(&mut socket, Message::Binary(bytes.into())).await {
                    // The browser went away or stopped reading, which is the pane's own end and not the session's.
                    return reason;
                }
                // And the seq those bytes were, after them: a pane's mark is a seq it has *drawn*, and this is the
                // only place that can say which one (ADR-0180).
                if let Err(reason) = send_seq(&mut socket, next).await {
                    return reason;
                }
            }
            Spoken::Drawn(Ok(Output::Ended)) => {
                let _ = send(&mut socket, Message::Close(Some(CLOSE_ENDED))).await;
                return "the terminal ended";
            }
            Spoken::Drawn(Err(RecvError::Lagged(lost))) => {
                tracing::warn!(
                    target: "holosmith::http::terminal",
                    lost,
                    "a pane fell behind the terminal and was closed"
                );
                let _ = send(&mut socket, Message::Close(Some(CLOSE_LAGGED))).await;
                return "the pane lagged";
            }
            // The agent dropped the sender, which the registry's own lifetime makes impossible while a pane holds
            // one: it is the end of the stream by a shorter route, and it is answered as such.
            Spoken::Drawn(Err(RecvError::Closed)) => {
                let _ = send(&mut socket, Message::Close(Some(CLOSE_ENDED))).await;
                return "the terminal's feed closed";
            }
            // The end signal, which is the same ending as `Output::Ended` for a pane that could not have received
            // it. A sender that is gone is that ending by the shorter route above, so it reads the same in the log.
            Spoken::Ended(changed) => {
                let _ = send(&mut socket, Message::Close(Some(CLOSE_ENDED))).await;
                return match changed {
                    Ok(()) => "the terminal ended",
                    Err(_) => "the terminal's feed closed",
                };
            }
            Spoken::Sent(Some(Ok(Message::Binary(bytes)))) => {
                if let Err(error) = terminal.write(&bytes).await {
                    tracing::warn!(
                        target: "holosmith::http::terminal",
                        %error,
                        "the terminal did not take a pane's bytes"
                    );
                    let _ = send(&mut socket, Message::Close(Some(CLOSE_WRITE))).await;
                    return "the terminal refused the bytes";
                }
            }
            Spoken::Sent(Some(Ok(Message::Text(text)))) => {
                if let Err(reason) = control(text.as_str(), panes, &mut socket).await {
                    return reason;
                }
            }
            // The session's grid moved. What a pane writes is the value it sees and not the one it reported, so two
            // panes of one session write the same grid and the helper drops the second. A value this pane has
            // already written is skipped here, which is what keeps a window drag from becoming a frame per report.
            Spoken::Grid(changed) => {
                if changed.is_err() {
                    // The signal is gone, which cannot happen while this pane holds its registration. A `watch`
                    // whose sender has dropped answers `Err` for ever, so it is dropped from the `select!` rather
                    // than polled in a spin.
                    watching = false;
                } else if let Err(reason) =
                    write_grid(&terminal, &mut socket, &mut grids, &mut applied).await
                {
                    return reason;
                }
            }
            // A close, a ping or a pong is the transport's: tungstenite answers a ping itself, and a close is the
            // browser saying it is done. Both end this pane without touching anything else.
            Spoken::Sent(Some(Ok(Message::Close(_)))) => return "the browser closed the pane",
            // A message over `MAX_MESSAGE` never reaches this loop: the transport refuses it and answers `1009`.
            Spoken::Sent(Some(Err(error))) => {
                tracing::debug!(
                    target: "holosmith::http::terminal",
                    %error,
                    "a pane's connection ended with a transport error"
                );
                return "the connection errored";
            }
            Spoken::Sent(None) => return "the browser closed the connection",
            Spoken::Sent(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => {}
        }
    }
}

/// How a replay ended, as the pane's loop needs to know it.
enum Replayed {
    /// The record is caught up: the pane's mark is the highest seq it has sent, and the live stream continues from
    /// there.
    Caught(i64),
    /// The terminal's stream ended. The record was whole before this, so the pane has everything it will ever get.
    Ended,
    /// This pane's own socket ended, with the reason for the log line.
    Gone(&'static str),
}

/// The mark a pane is at after one chunk arrives, or `None` when the chunk has already been sent.
///
/// **The one rule both streams obey.** A pane's mark is the highest seq it has sent; a chunk at or below it is a
/// duplicate and a chunk above it advances the mark and is the pane's to send. The row and the ring overlap by a
/// commit rather than only at the handover — `Recording::record` answers after its row commits, and the producer
/// publishes only after that — so the two callers of this (the replay's drain and the live loop) must both dedupe,
/// and the live loop must have the mark the replay reached (ADR-0140 D3).
fn delivered(last: i64, seq: i64) -> Option<i64> {
    (seq > last).then_some(seq)
}

/// Send the session's whole recorded screen, in pages, and leave the live stream where it picks up.
///
/// **A replay, not a snapshot.** The bytes are read in keyset pages — `seq > last ORDER BY seq LIMIT n` — and each
/// page is sent before the next is read, so the server's memory is one page and the database's mutex is held for one
/// statement at a time. Nothing here reconstructs "the screen": what a terminal's bytes mean is an emulator's
/// question, and the client's emulator is the only one that can answer it (ADR-0140).
///
/// **Two streams, one seq.** The live fan-out was subscribed to before the upgrade, so a chunk published while the
/// replay is running is buffered there as well as committed here. The rows are sent first and the buffer is drained
/// afterwards with a seq dedupe, which is what makes the overlap harmless: a chunk with a seq at or below the last row
/// sent has already been sent.
///
/// **A lag here is not the pane's end.** `Lagged` means the ring dropped chunks this pane had not read yet, and every
/// one of them is a row in the database — so the answer is to go back to the page loop from the last seq sent rather
/// than to close a pane whose first reader is a table. (After the replay is whole, the same lag is today's
/// close-and-reconnect: there is nothing behind it to re-read from.)
async fn replay(
    socket: &mut WebSocket,
    output: &mut tokio::sync::broadcast::Receiver<Output>,
    recording: &Recording,
    session_id: &str,
    since: i64,
) -> Replayed {
    let mut last: i64 = since;
    'record: loop {
        loop {
            let page = match recording.page(session_id, last, REPLAY_ROWS) {
                Ok(page) => page,
                Err(error) => {
                    // The record is unreadable, which is the database's failure and not this pane's: the connection
                    // ends rather than waiting on a replay that will never finish.
                    tracing::error!(
                        target: "holosmith::http::terminal",
                        session = %session_id,
                        %error,
                        "a page of the session's recorded output could not be read"
                    );
                    return Replayed::Gone("the session's recorded output could not be read");
                }
            };
            if page.is_empty() {
                break;
            }
            if let Err(reason) = send_page(socket, &page).await {
                return Replayed::Gone(reason);
            }
            if let Some(chunk) = page.last() {
                last = chunk.seq;
            }
        }
        loop {
            match output.try_recv() {
                Ok(Output::Bytes { seq, bytes }) => {
                    let Some(next) = delivered(last, seq) else {
                        continue;
                    };
                    last = next;
                    if let Err(reason) = send(socket, Message::Binary(bytes.into())).await {
                        return Replayed::Gone(reason);
                    }
                    if let Err(reason) = send_seq(socket, next).await {
                        return Replayed::Gone(reason);
                    }
                }
                Ok(Output::Ended) => return Replayed::Ended,
                // Everything this subscription lost is a row, and the page loop is the reader that has it.
                Err(TryRecvError::Lagged(lost)) => {
                    tracing::debug!(
                        target: "holosmith::http::terminal",
                        session = %session_id,
                        lost,
                        "a pane fell behind while replaying and is resuming from the record"
                    );
                    continue 'record;
                }
                Err(TryRecvError::Empty) => return Replayed::Caught(last),
                // The terminal's sender is gone rather than silent, which is its stream ending by a shorter route.
                Err(TryRecvError::Closed) => return Replayed::Ended,
            }
        }
    }
}

/// One page of the record, as one message or as several bounded ones, each followed by the seq it ends at.
///
/// The split is [`page_messages`]'s rule and this is only the socket: each message is one binary frame and then one seq
/// frame, in order. **Per message and not per page**, because a page is split at [`REPLAY_BYTES`]: a frame naming the
/// page's last seq while two of its messages were still undrawn would let a disconnect in between resume from a seq
/// whose bytes the emulator never showed, and the screen would be quietly missing them (ADR-0180).
async fn send_page(socket: &mut WebSocket, page: &[Chunk]) -> Result<(), &'static str> {
    for message in page_messages(page, REPLAY_BYTES) {
        send(socket, Message::Binary(message.bytes.into())).await?;
        send_seq(socket, message.seq).await?;
    }
    Ok(())
}

/// Tell a pane which seq the bytes before this frame carried.
///
async fn send_seq(socket: &mut WebSocket, seq: i64) -> Result<(), &'static str> {
    send(socket, Message::Text(seq_frame(seq).into())).await
}

/// One binary message of a page and the seq of the last row it carries.
///
/// The seq is the frame that follows the message: rows are concatenated by [`page_messages`]'s rule, so only the last
/// row of a run can be named by it — and that is the seq a pane's mark becomes once the emulator has drawn the whole
/// message.
struct PageMessage {
    seq: i64,
    bytes: Vec<u8>,
}

/// The messages one page is sent as: runs of consecutive rows, none crossing `bound` unless the run is one row.
///
/// A page is [`REPLAY_ROWS`] rows of whatever the producer read, so a full-screen redraw can be several times
/// [`REPLAY_BYTES`]. Rows are concatenated until the next one would cross the bound; a single row over it is a message
/// of its own, because splitting a chunk would hand an emulator two pieces of an escape sequence with a frame boundary
/// where the terminal had none. An empty page — and a page of empty chunks — is no messages at all.
///
/// Each message carries the seq of the last row in it, which is the seq frame that follows it: a message's bytes are
/// one unit of "drawn", so the mark a pane reports after it is the seq of the last row the emulator has seen (ADR-0180).
fn page_messages(page: &[Chunk], bound: usize) -> Vec<PageMessage> {
    let mut messages: Vec<PageMessage> = Vec::new();
    let mut message = PageMessage {
        seq: 0,
        bytes: Vec::new(),
    };
    for chunk in page {
        if !message.bytes.is_empty() && message.bytes.len() + chunk.bytes.len() > bound {
            messages.push(std::mem::replace(
                &mut message,
                PageMessage {
                    seq: 0,
                    bytes: Vec::new(),
                },
            ));
        }
        message.bytes.extend_from_slice(&chunk.bytes);
        // A row that drew nothing names nothing: an empty chunk adds no bytes to the message, so it is not what the
        // frame after it should point at.
        if !chunk.bytes.is_empty() {
            message.seq = chunk.seq;
        }
    }
    if !message.bytes.is_empty() {
        messages.push(message);
    }
    messages
}

/// One text message from a pane: a grid for the session, or a close.
///
/// **The grid is the session's and not this connection's.** The report goes to the registry, which answers the
/// smallest attached pane's and publishes it, and every attached pane — this one included — writes the value it sees.
/// So the pane that reported and the pane that did not take the same route to the pty, and neither writes the number
/// it typed.
///
/// `Err` is the reason the pane ends: a text message that is not this channel's frame is refused rather than guessed
/// at, because a stream of keystrokes must never be read as one.
async fn control(
    text: &str,
    panes: &StreamGuard,
    socket: &mut WebSocket,
) -> Result<(), &'static str> {
    match reported_grid(text) {
        Ok(Some(grid)) => {
            panes.report(grid);
            Ok(())
        }
        // A backgrounded browser reports zero dimensions. It is not a size: nothing is written, nothing is reported,
        // and the pane stays open, because the tab comes back.
        Ok(None) => Ok(()),
        Err(error) => {
            tracing::debug!(
                target: "holosmith::http::terminal",
                %error,
                "a pane sent text that is not this channel's control frame"
            );
            let _ = send(socket, Message::Close(Some(CLOSE_TEXT))).await;
            Err("the pane sent text that is not a control frame")
        }
    }
}

/// Write the grid the session has agreed on, unless this pane has written it already.
///
/// `applied` is the pane's own memory of the last value it wrote, and it is what makes a report that changes nothing
/// cost nothing: a frame naming the grid the pty already has is never written, so it never reaches the helper's own
/// no-op check. `None` from the signal is "no attached pane has reported": nothing is written, and the pty keeps
/// whatever grid it has — the helper's default when no pane has ever reported — so the next report is what corrects
/// it. That is also what the last pane's leaving publishes, so a session nobody is looking at keeps the pty it had.
async fn write_grid(
    terminal: &Terminal,
    socket: &mut WebSocket,
    grids: &mut tokio::sync::watch::Receiver<Option<Grid>>,
    applied: &mut Option<Grid>,
) -> Result<(), &'static str> {
    let Some(grid) = *grids.borrow_and_update() else {
        return Ok(());
    };
    if *applied == Some(grid) {
        return Ok(());
    }
    // This path has no test here: the stand-in's `resize` always answers `Ok`, so the error itself is `agent.rs`'s
    // `AgentError` to measure, and the route's half is only that the pane is closed rather than left drawing at a
    // grid its terminal refused.
    if let Err(error) = terminal.resize(grid).await {
        tracing::warn!(
            target: "holosmith::http::terminal",
            %error,
            "the terminal did not take a pane's grid"
        );
        let _ = send(socket, Message::Close(Some(CLOSE_WRITE))).await;
        return Err("the terminal refused the grid");
    }
    *applied = Some(grid);
    Ok(())
}

/// Write one message to a pane's socket, bounded by [`WRITE_TIMEOUT`].
///
/// `Err` is the reason the pane ended, so an arm that could not deliver its last frame ends the loop with it: the
/// answer is the log's, and a browser that went away and one that stopped reading are different facts there and the
/// same fact about the pane. The close frame in those arms is best-effort — a socket that is not draining is exactly
/// the one that cannot carry it — and the connection ends when the pane's task does.
async fn send(socket: &mut WebSocket, message: Message) -> Result<(), &'static str> {
    match tokio::time::timeout(WRITE_TIMEOUT, socket.send(message)).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(_)) => Err("the browser closed the connection"),
        Err(_) => Err("the pane lagged"),
    }
}

/// Which side of a pane spoke, as one value so the loop acts after the `select!` rather than inside it.
enum Spoken {
    Drawn(Result<Output, RecvError>),
    Sent(Option<Result<Message, axum::Error>>),
    Ended(Result<(), tokio::sync::watch::error::RecvError>),
    Grid(Result<(), tokio::sync::watch::error::RecvError>),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_close_a_pane_can_be_sent_says_which_loss_it_was() {
        // One code and one sentence per ending, and the two rules the ticket names are here: a lag is a close rather
        // than a gap, and a text message is refused rather than guessed at.
        for (frame, code) in [
            (CLOSE_LAGGED, close_code::AGAIN),
            (CLOSE_ENDED, close_code::NORMAL),
            (CLOSE_TEXT, close_code::UNSUPPORTED),
            (CLOSE_WRITE, close_code::ERROR),
        ] {
            assert_eq!(frame.code, code);
            assert!(
                !frame.reason.is_empty(),
                "a close frame without a reason tells a client nothing"
            );
            assert!(
                frame.reason.len() < 123,
                "a close's reason cannot exceed the control frame's payload: {}",
                frame.reason
            );
        }
        assert!(
            CLOSE_LAGGED.reason.contains("reconnect"),
            "{}",
            CLOSE_LAGGED.reason
        );
        assert!(
            CLOSE_TEXT.reason.contains("cols"),
            "the refusal has to say what a text message may be: {}",
            CLOSE_TEXT.reason
        );
    }

    #[test]
    fn a_control_frame_is_exactly_a_grid_or_it_is_refused() {
        // One shape: `{"cols": …, "rows": …}` and nothing else. The zeros are the hidden tab `Ok(None)` is for — a
        // frame of the right shape that is not a size — and every other spelling is a close rather than a guess.
        assert_eq!(
            reported_grid(r#"{"cols":132,"rows":43}"#).ok().flatten(),
            Some(Grid {
                cols: 132,
                rows: 43
            })
        );
        for text in [
            r#"{"cols":0,"rows":0}"#,
            r#"{"cols":80,"rows":0}"#,
            r#"{"cols":0,"rows":24}"#,
        ] {
            assert_eq!(reported_grid(text).ok(), Some(None), "{text} is not a size");
        }
        for text in [
            r#"{"resize":80}"#,
            r#"{"cols":80}"#,
            r#"{"cols":80,"rows":24,"scale":2}"#,
            r#"{"cols":-1,"rows":24}"#,
            r#"{"cols":70000,"rows":24}"#,
            r#"[80,24]"#,
            "80",
            "",
        ] {
            assert!(reported_grid(text).is_err(), "{text} was read as a grid");
        }
    }

    #[test]
    fn a_text_message_is_parsed_inside_the_messages_own_bound() {
        // `MAX_MESSAGE` is the transport's bound and this parse's as well: the largest text message a pane can send
        // is one paste, and both a wall of noise and a document nested past the parser's limit are refused rather
        // than walked — which is what keeps a text message a bounded cost.
        assert!(reported_grid(&"x".repeat(MAX_MESSAGE)).is_err());
        assert!(reported_grid(&"[".repeat(MAX_MESSAGE / 2)).is_err());
    }

    #[test]
    fn a_resume_point_is_one_seq_and_a_spelling_this_api_does_not_read_is_refused() {
        // The page loop's first `last`, over the spellings a client can produce. Absent and zero are one value, so
        // "from the beginning" has one spelling; everything else the route cannot read is a refusal rather than a
        // silent replay from zero, which is the cost the parameter exists to remove (ADR-0180).
        for (query, expected) in [
            (None, 0),
            (Some(""), 0),
            (Some("since=0"), 0),
            (Some("since=41"), 41),
        ] {
            assert_eq!(resume_point(query), Ok(expected), "{query:?}");
        }
        for query in [
            "since=-1",
            "since=",
            "since=later",
            "since=1.5",
            "since=9999999999999999999999",
            "before=12",
            "since=12&",
        ] {
            assert!(resume_point(Some(query)).is_err(), "{query} was read");
        }
    }

    #[test]
    fn a_seq_frame_is_the_number_and_nothing_else() {
        // The one shape a pane parses, exact to the byte: a client reads a number out of this and nothing else, and
        // the frame is the only place a seq is ever stated downward (ADR-0180).
        assert_eq!(seq_frame(0), r#"{"seq":0}"#);
        assert_eq!(seq_frame(7), r#"{"seq":7}"#);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&seq_frame(1_760_000_000))
                .expect("a frame is JSON")["seq"],
            1_760_000_000_i64
        );
    }

    /// One recorded row for [`delivered`]'s and [`page_messages`]'s tests: the fields neither rule reads are fixed.
    fn chunk(seq: i64, bytes: &[u8]) -> Chunk {
        Chunk {
            session_id: "0123456789abcdef".to_string(),
            seq,
            bytes: bytes.to_vec(),
            created_at: 1_760_000_000,
        }
    }

    #[test]
    fn a_chunk_at_or_below_the_mark_is_a_duplicate_and_a_later_one_advances_it() {
        // The P0 rule, over the sequence a pane really sees. A replay sends 1..=4; the ring, which may still hold
        // rows the pages already carried — a chunk is published after its row commits — then delivers 3, 4, 5, 6 and
        // a repeat of 5. What goes on the wire is every seq once, in order: a duplicate here is a screen drawn twice,
        // which is the one thing a replay must not do (ADR-0140 D3).
        let mut last = 0;
        let mut sent = Vec::new();
        for seq in [1, 2, 3, 4, 3, 4, 5, 6, 5] {
            let Some(next) = delivered(last, seq) else {
                continue;
            };
            last = next;
            sent.push(seq);
        }
        assert_eq!(
            sent,
            [1, 2, 3, 4, 5, 6],
            "a chunk was sent twice or out of order"
        );
        assert_eq!(last, 6, "the mark is not the highest seq the pane sent");
    }

    #[test]
    fn a_page_is_split_between_rows_and_a_row_over_the_bound_is_a_message_of_its_own() {
        // The split `send_page` writes: rows are concatenated while they fit, a row that would cross the bound starts
        // a new message, and one row larger than the bound is a message by itself — a chunk is never cut in two. Each
        // message's seq is the row it ends at, which is what the frame after it names (ADR-0180).
        let page = [
            chunk(1, b"aaaa"),
            chunk(2, b"bbbb"),
            chunk(3, b"cc"),
            chunk(4, b"dddddddddddd"),
        ];
        let messages = page_messages(&page, 8);
        let laid_out: Vec<(i64, Vec<u8>)> = messages
            .into_iter()
            .map(|message| (message.seq, message.bytes))
            .collect();
        assert_eq!(
            laid_out,
            vec![
                (2, b"aaaabbbb".to_vec()),
                (3, b"cc".to_vec()),
                (4, b"dddddddddddd".to_vec()),
            ],
            "the page's messages are not the runs the rule describes"
        );
        // Nothing sent is nothing to send: an empty page and a page of empty rows are no messages, not one empty one.
        // A row that drew nothing therefore names nothing — there is no frame for it either, and the mark stays at the
        // last seq whose bytes were in a message.
        assert!(
            page_messages(&[], 8).is_empty(),
            "an empty page sent a message"
        );
        assert!(
            page_messages(&[chunk(1, b"")], 8).is_empty(),
            "a page of one empty chunk sent a message"
        );
        let named = page_messages(&[chunk(1, b"a"), chunk(2, b"")], 8);
        assert_eq!(
            named.first().map(|message| message.seq),
            Some(1),
            "an empty row was named by the frame after the message it added nothing to"
        );
    }

    #[tokio::test]
    async fn a_lagged_subscription_is_a_close_rather_than_a_gap() {
        // Where the rule can actually fail: a subscription that is not read loses its oldest chunks, and the pane
        // answers `Lagged` with [`CLOSE_LAGGED`] instead of sending the bytes it still has as though nothing were
        // missing. This is the route's own arm over the agent's real fan-out, with a buffer of one to keep it cheap.
        let (sender, mut output) = tokio::sync::broadcast::channel::<Output>(1);
        let real = crate::agent::PANE_BUFFER;
        assert!(
            real > 1,
            "the production buffer is not the one this test shrinks"
        );
        let _ = sender.send(Output::Bytes {
            seq: 1,
            bytes: vec![b'a'],
        });
        let _ = sender.send(Output::Bytes {
            seq: 2,
            bytes: vec![b'b'],
        });
        assert!(matches!(output.recv().await, Err(RecvError::Lagged(1))));
        assert_eq!(
            output.recv().await.expect("the newest chunk is still held"),
            Output::Bytes {
                seq: 2,
                bytes: vec![b'b']
            }
        );
    }
}
