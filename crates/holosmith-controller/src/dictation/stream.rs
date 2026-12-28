//! Thin WebSocket driver for one dictation hold: socket I/O, the max-hold and inbound idle timers, and the one
//! spawned inference task.
//!
//! All policy is in [`super::session::Session`]. This module executes its effects in order, maps transport and join
//! errors to static failure tokens, cancels on every abnormal exit, aborts any in-flight inference and releases the
//! hold. Only metadata (reason, duration, byte and call counts) is logged; audio and transcript never are.

use std::pin::Pin;
use std::sync::Arc;
use std::time::Instant;

use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket};
use tokio::task::{JoinError, JoinHandle};

use super::client::{DictationService, encode_wav};
use super::session::{Effect, InferKind, Session};
use super::{
    CLOSE_CODE_UNSUPPORTED, CLOSE_REASON_INVALID_FRAME, DictationClientFrame, DictationError,
    DictationHold, DictationLimits, ERROR_INVALID_FRAME,
};

/// Drive one upgraded dictation socket to its close, releasing `hold` on every exit.
pub(crate) async fn run(
    mut socket: WebSocket,
    service: Arc<dyn DictationService>,
    limits: DictationLimits,
    hold: DictationHold,
) {
    let mut hold = Some(hold);
    let started = Instant::now();
    let mut session = Session::new();
    let max_hold = tokio::time::sleep(limits.max_hold);
    tokio::pin!(max_hold);
    let idle = tokio::time::sleep(limits.idle_timeout);
    tokio::pin!(idle);
    let reset_idle = |listening: bool, sleep: Pin<&mut tokio::time::Sleep>| {
        if listening {
            sleep.reset(tokio::time::Instant::now() + limits.idle_timeout);
        }
    };
    let mut max_pending = true;
    let mut in_flight: Option<(u64, JoinHandle<Result<String, DictationError>>)> = None;
    let mut audio_bytes: usize = 0;
    let mut infer_count: u32 = 0;
    let mut final_segments: u32 = 0;
    let mut ended_reason: &'static str = "cancelled";

    tracing::debug!(target: "holosmith::dictation", "a dictation stream opened");

    'run: loop {
        enum Selected {
            MaxHold,
            IdleTimeout,
            Message(Option<Result<Message, axum::Error>>),
            Inference(u64, Result<Result<String, DictationError>, JoinError>),
        }

        let selected = tokio::select! {
            _ = &mut max_hold, if max_pending => Selected::MaxHold,
            _ = &mut idle, if session.listening() => Selected::IdleTimeout,
            message = socket.recv() => Selected::Message(message),
            (id, result) = await_inference(&mut in_flight) => Selected::Inference(id, result),
        };

        let effects = match selected {
            Selected::MaxHold => {
                max_pending = false;
                session.on_max_hold()
            }
            Selected::IdleTimeout => session.on_idle_timeout(),
            Selected::Inference(id, outcome) => {
                in_flight = None;
                let result = match outcome {
                    Ok(result) => result,
                    Err(_) => Err(DictationError::Failed),
                };
                session.on_inference(id, result)
            }
            Selected::Message(message) => match message {
                Some(Ok(Message::Binary(bytes))) => {
                    reset_idle(session.listening(), idle.as_mut());
                    audio_bytes = audio_bytes.saturating_add(bytes.len());
                    session.on_bytes(&bytes)
                }
                Some(Ok(Message::Text(text))) => match DictationClientFrame::parse(text.as_str()) {
                    Ok(DictationClientFrame::Stop) => {
                        let effects = session.on_stop();
                        if !session.listening() {
                            max_pending = false;
                        }
                        effects
                    }
                    Err(_) => {
                        session.on_cancel();
                        max_pending = false;
                        vec![
                            Effect::Frame(super::DictationServerFrame::Error(
                                ERROR_INVALID_FRAME.to_string(),
                            )),
                            Effect::Close {
                                code: CLOSE_CODE_UNSUPPORTED,
                                reason: CLOSE_REASON_INVALID_FRAME,
                            },
                        ]
                    }
                },
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => {
                    session.on_cancel();
                    break 'run;
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {
                    reset_idle(session.listening(), idle.as_mut());
                    continue 'run;
                }
            },
        };

        for effect in effects {
            match effect {
                Effect::Frame(frame) => {
                    let Ok(json) = serde_json::to_string(&frame) else {
                        session.on_cancel();
                        ended_reason = "serialization failed";
                        break 'run;
                    };
                    if send_message(&mut socket, Message::Text(json.into()), limits.send_timeout)
                        .await
                        .is_err()
                    {
                        session.on_cancel();
                        ended_reason = "send failed";
                        break 'run;
                    }
                }
                Effect::Infer { id, kind, pcm, .. } => {
                    if kind == InferKind::Final {
                        final_segments = final_segments.saturating_add(1);
                    }
                    let wav = encode_wav(&pcm);
                    let service = Arc::clone(&service);
                    let timeout = limits.infer_timeout;
                    let handle = tokio::spawn(async move {
                        match tokio::time::timeout(timeout, service.infer(wav)).await {
                            Ok(result) => result,
                            Err(_) => Err(DictationError::Unavailable),
                        }
                    });
                    infer_count = infer_count.saturating_add(1);
                    in_flight = Some((id, handle));
                }
                Effect::Close { code, reason } => {
                    if let Some((_, handle)) = in_flight.take() {
                        handle.abort();
                    }
                    // Release the hold before the client can observe the close frame.
                    drop(hold.take());
                    let close = CloseFrame {
                        code,
                        reason: Utf8Bytes::from_static(reason),
                    };
                    let _ = send_message(
                        &mut socket,
                        Message::Close(Some(close)),
                        limits.send_timeout,
                    )
                    .await;
                    ended_reason = reason;
                    if reason == super::CLOSE_REASON_UNAVAILABLE
                        || reason == super::CLOSE_REASON_FAILED
                    {
                        tracing::warn!(
                            target: "holosmith::dictation",
                            reason,
                            "a dictation service call failed"
                        );
                    }
                    break 'run;
                }
            }
        }
    }

    if let Some((_, handle)) = in_flight.take() {
        handle.abort();
    }
    drop(hold.take());
    tracing::debug!(
        target: "holosmith::dictation",
        reason = ended_reason,
        duration_ms = started.elapsed().as_millis() as u64,
        audio_bytes,
        infer_count,
        final_segments,
        "a dictation stream closed"
    );
}

async fn await_inference(
    in_flight: &mut Option<(u64, JoinHandle<Result<String, DictationError>>)>,
) -> (u64, Result<Result<String, DictationError>, JoinError>) {
    match in_flight.as_mut() {
        Some((id, handle)) => {
            let id = *id;
            let result = handle.await;
            (id, result)
        }
        None => std::future::pending().await,
    }
}

async fn send_message(
    socket: &mut WebSocket,
    message: Message,
    timeout: std::time::Duration,
) -> Result<(), ()> {
    match tokio::time::timeout(timeout, socket.send(message)).await {
        Ok(Ok(())) => Ok(()),
        _ => Err(()),
    }
}
