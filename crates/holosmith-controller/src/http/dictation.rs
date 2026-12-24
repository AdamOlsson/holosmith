//! `GET /api/dictation` and the Origin-checked `GET /api/dictation/stream` WebSocket handshake.
//!
//! The status route probes fresh each request; the stream handshake refuses a bad upgrade, a wrong Origin, an
//! unavailable service and then a busy machine-wide hold, in that order, before upgrading. No handler here writes a
//! pty, database row, event or recording, and none logs transcript or audio.

use axum::Json;
use axum::extract::ws::{WebSocketUpgrade, rejection::WebSocketUpgradeRejection};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};

use crate::dictation::{DictationRefusal, MAX_AUDIO_FRAME, stream};
use crate::http::app::AppState;
use crate::http::error::ApiError;
use crate::http::guard::Guards;

/// `GET /api/dictation`: the machine's current dictation availability and backend.
pub async fn status_route(state: &AppState) -> Response {
    Json(state.dictation.status().await).into_response()
}

/// `GET /api/dictation/stream`: the handshake order and the upgraded stream task.
pub async fn stream_route(
    state: &AppState,
    guards: &Guards,
    headers: &HeaderMap,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let Ok(upgrade) = upgrade else {
        return ApiError::bad_handshake().into_response();
    };
    if !guards.origin_accepted(headers) {
        return ApiError::bad_origin_dictation().into_response();
    }
    match state.dictation.begin().await {
        Ok(hold) => {
            let service = state.dictation.service();
            let limits = state.dictation.limits();
            upgrade
                .max_message_size(MAX_AUDIO_FRAME)
                .max_frame_size(MAX_AUDIO_FRAME)
                .on_upgrade(move |socket| async move {
                    stream::run(socket, service, limits, hold).await;
                })
                .into_response()
        }
        Err(DictationRefusal::Unavailable) => ApiError::dictation_unavailable().into_response(),
        Err(DictationRefusal::Busy) => ApiError::dictation_busy().into_response(),
    }
}
