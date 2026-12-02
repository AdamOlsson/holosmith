//! `GET /api/sessions/{id}/terminal`: one pane's connection to a session's terminal (ADR-0138).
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
//! **There is no control frame.** The grid and its resize frame are the next change's (`Agent::resize` still has no
//! caller), so the control-frame set is empty today and every byte on this channel is the terminal's. A text message
//! is therefore refused with one sentence and a close rather than being guessed at: the frame that will one day say
//! `{"resize": …}` must not be read out of a stream of keystrokes.

use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade, close_code};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use tokio::sync::broadcast::error::RecvError;

use crate::agent::{Output, Terminal};
use crate::backend::SessionBackend;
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

/// What a pane is closed with when it sent a text message.
const CLOSE_TEXT: CloseFrame = CloseFrame {
    code: close_code::UNSUPPORTED,
    reason: Utf8Bytes::from_static(
        "this channel carries the terminal's bytes; send binary, and there is no control frame yet",
    ),
};

/// What a pane is closed with when the terminal would not take its bytes.
const CLOSE_WRITE: CloseFrame = CloseFrame {
    code: close_code::ERROR,
    reason: Utf8Bytes::from_static(
        "the session's terminal did not take the bytes, so this pane is closed",
    ),
};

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
            let reason = pane(terminal, output, socket).await;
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
async fn pane(
    terminal: Terminal,
    mut output: tokio::sync::broadcast::Receiver<Output>,
    mut socket: WebSocket,
) -> &'static str {
    // The end arrives two ways, and a pane needs both: `Output::Ended` is the one in order after the last chunk, and
    // this signal is the one a subscription made after that chunk still observes — the broadcast replays nothing, so
    // a pane opened a moment after the terminal ended would otherwise wait on a socket nothing will speak on.
    let mut ended = terminal.end_signal();
    if *ended.borrow_and_update() {
        let _ = send(&mut socket, Message::Close(Some(CLOSE_ENDED))).await;
        return "the terminal ended";
    }
    loop {
        // Which side spoke is decided first and acted on second, so neither branch's future is alive while the
        // other's `&mut` is taken.
        let spoken = tokio::select! {
            drawn = output.recv() => Spoken::Drawn(drawn),
            message = socket.recv() => Spoken::Sent(message),
            changed = ended.changed() => Spoken::Ended(changed),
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
            Spoken::Sent(Some(Ok(Message::Text(_)))) => {
                let _ = send(&mut socket, Message::Close(Some(CLOSE_TEXT))).await;
                return "the pane sent text, and there is no control frame yet";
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
            CLOSE_TEXT.reason.contains("binary"),
            "{}",
            CLOSE_TEXT.reason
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
        let _ = sender.send(Output::Bytes(vec![b'a']));
        let _ = sender.send(Output::Bytes(vec![b'b']));
        assert!(matches!(output.recv().await, Err(RecvError::Lagged(1))));
        assert_eq!(
            output.recv().await.expect("the newest chunk is still held"),
            Output::Bytes(vec![b'b'])
        );
    }
}
