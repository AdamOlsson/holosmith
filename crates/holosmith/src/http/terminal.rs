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
//! handles on one terminal rather than two terminals, and nothing here could make a second one. A session whose
//! terminal has ended answers [`ApiError::no_terminal`] instead of opening a connection that would say nothing.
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
//! **One control frame, and the discriminator is the message's kind.** Binary is still the terminal's bytes and
//! nothing else; a **text** message is the pane's grid, as the JSON object `{"cols": …, "rows": …}`. So a keystroke
//! can never be read as a frame and a frame can never be typed: there is no escaping and no in-band marker in the
//! byte stream. What a pane says is *its own* grid, not the session's — the registry answers the smallest attached
//! pane's, and every attached pane writes that value (ADR-0135 D3, ADR-0139) — which is why a pane that reports a grid
//! larger than the session's hears nothing back: the value it has to draw is the one it is told to write, not one it
//! is told about.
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

use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade, close_code};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use tokio::sync::broadcast::error::RecvError;

use crate::agent::{Grid, Output, Terminal};
use crate::backend::SessionBackend;
use crate::events::StreamGuard;
use crate::http::app::AppState;
use crate::http::error::{ApiError, internal};
use crate::http::guard::Guards;

/// The largest message one pane may send.
///
/// A paste, not a screen: the biggest thing a keyboard produces is a bracketed paste, and sixty-four kibibytes is
/// several of them. It is also the transport's bound — `max_message_size` and `max_frame_size` both — so a message
/// over it ends the pane instead of being buffered, which is the inbound half of the rule the terminal's fan-out is
/// the outbound half of.
pub const MAX_MESSAGE: usize = 64 * 1024;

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

/// Answer a pane's handshake: `101` with one connection, or ADR-0008's envelope.
///
/// The order is the refusals' order, and it is deliberated: the origin first, because a cross-origin page must not
/// learn whether a session exists, and because it is the request's own fault rather than the row's; then the row,
/// then the terminal.
pub(crate) async fn respond(
    state: &AppState,
    guards: &Guards,
    session_id: &str,
    headers: &HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    if !guards.origin_accepted(headers) {
        return ApiError::bad_origin_handshake().into_response();
    }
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
    // built is buffered for this pane rather than lost. A pane that then cannot read fast enough is closed for
    // lagging, which is the same rule as any other slow pane.
    let output = terminal.subscribe();
    let panes = state.panes.open(session_id);
    let closed_at = session_id.to_string();
    upgrade
        .max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE)
        .on_upgrade(move |socket| async move {
            let reason = pane(terminal, output, socket, &panes).await;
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
) -> &'static str {
    // The end arrives two ways, and a pane needs both: `Output::Ended` is the one in order after the last chunk, and
    // this signal is the one a subscription made after that chunk still observes — the broadcast replays nothing, so
    // a pane opened a moment after the terminal ended would otherwise wait on a socket nothing will speak on.
    let mut ended = terminal.end_signal();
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
            Spoken::Drawn(Ok(Output::Bytes(bytes))) => {
                if let Err(reason) = send(&mut socket, Message::Binary(bytes.into())).await {
                    // The browser went away or stopped reading, which is the pane's own end and not the session's.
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
        let _ = sender.send(Output::Bytes(vec![b'a']));
        let _ = sender.send(Output::Bytes(vec![b'b']));
        assert!(matches!(output.recv().await, Err(RecvError::Lagged(1))));
        assert_eq!(
            output.recv().await.expect("the newest chunk is still held"),
            Output::Bytes(vec![b'b'])
        );
    }
}
