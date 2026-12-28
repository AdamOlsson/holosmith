//! The Update report, trigger and log routes (ADR-0212); the repair route beside them is
//! `http::update_repair` (ADR-0216).

use axum::Json;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;

use crate::http::app::AppState;
use crate::http::error::ApiError;

#[derive(Debug, Serialize)]
struct StartedBody {
    started: bool,
}

/// `GET /api/update`: the report or idle, always `200` JSON.
pub async fn report_route(state: &AppState) -> Response {
    Json(state.update.report().await).into_response()
}

/// `POST /api/update`: `202 {"started":true}`, `409 update_running`, or the refusal envelope.
pub async fn trigger_route(state: &AppState) -> Response {
    if state.drain.is_draining() {
        return ApiError::draining().into_response();
    }
    match state.update.trigger().await {
        Ok(()) => (StatusCode::ACCEPTED, Json(StartedBody { started: true })).into_response(),
        Err(error) => error.into_response(),
    }
}

/// `GET /api/update/log`: the log tail as `text/plain; charset=utf-8`, empty when no log exists.
pub fn log_route(state: &AppState) -> Response {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        state.update.read_log(),
    )
        .into_response()
}
