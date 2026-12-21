//! The three Retrospective routes: status, trigger and one current report (ADR-0211).

use axum::Json;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;

use crate::http::app::AppState;
use crate::http::error::ApiError;
use crate::retrospect::{ReportError, TriggerOutcome};

#[derive(Debug, Serialize)]
struct ReportBody {
    stamp: String,
    title: String,
}

#[derive(Debug, Serialize)]
struct StatusBody {
    running: bool,
    error: Option<String>,
    reports: Vec<ReportBody>,
}

#[derive(Debug, Serialize)]
struct StartedBody {
    started: bool,
}

#[derive(Debug, Serialize)]
struct NothingNewBody {
    started: bool,
    reason: &'static str,
}

/// `GET /api/retrospect`: run status and current report list, always `200`.
pub fn status_route(state: &AppState) -> Response {
    let status = state.retrospect.status();
    let reports = state
        .retrospect
        .reports()
        .into_iter()
        .map(|summary| ReportBody {
            stamp: summary.stamp,
            title: summary.title,
        })
        .collect();
    Json(StatusBody {
        running: status.running,
        error: status.error,
        reports,
    })
    .into_response()
}

/// `POST /api/retrospect`: `202 {"started":true}`, `200 {"started":false,"reason":"nothing_new"}`, or an
/// ADR-0008 error envelope.
pub async fn trigger_route(state: &AppState) -> Response {
    if state.drain.is_draining() {
        return ApiError::draining().into_response();
    }
    match state.retrospect.trigger().await {
        TriggerOutcome::Started => {
            (StatusCode::ACCEPTED, Json(StartedBody { started: true })).into_response()
        }
        TriggerOutcome::NothingNew => (
            StatusCode::OK,
            Json(NothingNewBody {
                started: false,
                reason: "nothing_new",
            }),
        )
            .into_response(),
        TriggerOutcome::Failed(error) => error.into_response(),
    }
}

/// `GET /api/retrospect/reports/{stamp}`: markdown for a current report or the `404` envelope.
pub fn report_route(state: &AppState, stamp: &str) -> Response {
    match state.retrospect.report(stamp) {
        Ok(markdown) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/markdown; charset=utf-8")],
            markdown,
        )
            .into_response(),
        Err(ReportError::NotFound) => ApiError::unknown_report().into_response(),
        Err(error) => {
            tracing::warn!(
                target: "holosmith::http",
                stamp = %stamp,
                %error,
                "a retrospective report could not be read"
            );
            ApiError::internal().into_response()
        }
    }
}
