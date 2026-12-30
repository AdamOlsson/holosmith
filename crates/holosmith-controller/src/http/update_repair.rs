//! `POST /api/update/repair`: one Update repair session, started from the failed update's commit
//! (ADR-0216).
//!
//! The route owns only the repair-specific decisions — the empty-object body, the fixed project,
//! model and thinking, the report status and commit checks, and the evidence snapshot under the
//! session's agent directory. The row is created through the same lookup, cap, eviction and
//! handout path `POST /api/sessions` uses, with an id reserved before the insert so the evidence
//! path is known first.

use std::path::Path;
use std::sync::PoisonError;

use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use serde_json::Value;

use crate::agent;
use crate::exit;
use crate::git::worktree::{self, repository_of};
use crate::http::app::AppState;
use crate::http::error::{ApiError, internal};
use crate::http::sessions::{self, SessionSpec};
use crate::update::{EVIDENCE_DIR, UpdateReport};

/// The fixed project an update repair session runs in.
const REPAIR_PROJECT: &str = "holosmith";

/// The fixed model an update repair session uses.
const REPAIR_MODEL: &str = "deepseek-v4.1-flash";

/// The fixed thinking level an update repair session uses.
const REPAIR_THINKING: &str = "high";

/// The repair body is exactly the empty JSON object `{}`.
fn parse_body(bytes: &[u8]) -> Result<(), ApiError> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| ApiError::bad_repair_body())?;
    let object = value.as_object().ok_or_else(ApiError::bad_repair_body)?;
    if !object.is_empty() {
        return Err(ApiError::bad_repair_body());
    }
    Ok(())
}

/// Answer `POST /api/update/repair`: `202` with the created session row plus `events`, `Location:
/// /api/sessions/{id}`, or ADR-0008's envelope.
pub async fn repair(
    state: &AppState,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let body = match body {
        Ok(body) => body,
        Err(_) => return ApiError::bad_repair_body().into_response(),
    };
    if let Err(error) = parse_body(&body) {
        return error.into_response();
    }
    let key = match sessions::idempotency_key(&headers) {
        Ok(key) => key,
        Err(error) => return error.into_response(),
    };
    // The key's row wins over every refusal, including a drain or a report that changed since the
    // first attempt: a retry answers the session it already created and writes nothing.
    match sessions::lookup_key(state, key) {
        Ok(Some(existing)) => return sessions::created(existing),
        Ok(None) => {}
        Err(error) => return error.into_response(),
    }
    let (report, base_commit) = match preconditions(state).await {
        Ok(accepted) => accepted,
        Err(refusal) => {
            // Stage the refusal through the shared slot path so its lock-scoped key lookup runs
            // before the refusal: a concurrent same-key create that inserted after the upfront
            // lookup wins, and a refusal never snapshots, evicts or inserts.
            let spec = repair_spec(None);
            return match sessions::slot_for(state, &spec, key, Some(refusal), None).await {
                Ok((session, inserted)) => {
                    sessions::hand_off(state, session, inserted, false).await
                }
                Err(error) => error.into_response(),
            };
        }
    };
    let spec = repair_spec(base_commit);
    let id = match sessions::allocate_id(state) {
        Ok(id) => id,
        Err(error) => return error.into_response(),
    };
    let pi_home = agent::home(&state.config.data_root, &id);
    let update = state.update.clone();
    let snapshot =
        tokio::task::spawn_blocking(move || update.snapshot_evidence(&pi_home, &report)).await;
    match snapshot {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            remove_prepared_evidence(state, &id);
            return internal("snapshot_evidence", error).into_response();
        }
        Err(error) => {
            remove_prepared_evidence(state, &id);
            return internal("snapshot_evidence", error).into_response();
        }
    }
    match sessions::slot_for(state, &spec, key, None, Some(&id)).await {
        Ok((session, inserted)) => {
            if !inserted {
                remove_prepared_evidence(state, &id);
            }
            sessions::hand_off(state, session, inserted, false).await
        }
        Err(error) => {
            remove_prepared_evidence(state, &id);
            error.into_response()
        }
    }
}

/// The fixed repair row, with the route's commit when it passed the checks.
fn repair_spec(base_commit: Option<String>) -> SessionSpec {
    SessionSpec {
        project: REPAIR_PROJECT.to_string(),
        model: REPAIR_MODEL.to_string(),
        thinking: REPAIR_THINKING.to_string(),
        network: false,
        base_commit,
    }
}

/// The repair's ordered decisions after the key's lookup: the machine's refusals, the current
/// report's status, the fixed project's presence and normal refusals, and the report commit's
/// presence in the project repository.
async fn preconditions(state: &AppState) -> Result<(UpdateReport, Option<String>), ApiError> {
    if let Some(refusal) = sessions::machine_refusal(state, REPAIR_MODEL).await {
        return Err(refusal);
    }
    let report = state.update.report().await;
    if !matches!(report.status.as_str(), "failed" | "rolled_back") {
        return Err(ApiError::update_not_failed(&report.status));
    }
    let repository = repository_of(&state.config.projects_root, REPAIR_PROJECT);
    if !repository.exists() {
        return Err(ApiError::project_missing(REPAIR_PROJECT, &repository));
    }
    if let Some(refusal) = sessions::refuse_project(state, REPAIR_PROJECT).await {
        return Err(refusal);
    }
    let base_commit = match report.commit.clone() {
        Some(commit) => {
            let checked_repository = repository.clone();
            let checked_commit = commit.clone();
            let found = tokio::task::spawn_blocking(move || {
                worktree::has_commit(&checked_repository, &checked_commit)
            })
            .await
            .map_err(|error| internal("has_commit", error))?
            .map_err(|error| internal("has_commit", error))?;
            if !found {
                return Err(ApiError::unknown_commit(&commit, &repository));
            }
            Some(commit)
        }
        None => None,
    };
    Ok((report, base_commit))
}

/// Remove this route's prepared evidence for a session id that has no row, without touching an
/// existing session tree.
///
/// Only `<data_root>/sessions/<id>/pi-home/update` and the parent directories left empty after
/// removing it are removed. A row for `id` owns its evidence (a readback failure after the insert,
/// or an id collision), so nothing is removed when that row exists.
fn remove_prepared_evidence(state: &AppState, id: &str) {
    let row_exists = {
        let database = state
            .database
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match database.sessions().get(id) {
            Ok(row) => row.is_some(),
            Err(error) => {
                tracing::warn!(
                    target: "holosmith::http::update_repair",
                    session = %id,
                    %error,
                    "the prepared update repair evidence was left because the session row could not be read"
                );
                return;
            }
        }
    };
    if row_exists {
        return;
    }
    let session = exit::session_dir(&state.config.data_root, id);
    let pi_home = agent::home(&state.config.data_root, id);
    remove_evidence_dir(&pi_home.join(EVIDENCE_DIR), id);
    remove_empty_dir(&pi_home, id);
    remove_empty_dir(&session, id);
}

/// Remove the route's evidence directory, best effort.
fn remove_evidence_dir(path: &Path, id: &str) {
    match std::fs::remove_dir_all(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => tracing::warn!(
            target: "holosmith::http::update_repair",
            session = %id,
            path = %path.display(),
            %error,
            "the prepared update repair evidence could not be removed"
        ),
    }
}

/// Remove a parent directory only when removing the evidence left it empty, best effort.
fn remove_empty_dir(path: &Path, id: &str) {
    match std::fs::remove_dir(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) if error.kind() == std::io::ErrorKind::DirectoryNotEmpty => {}
        Err(error) => tracing::warn!(
            target: "holosmith::http::update_repair",
            session = %id,
            path = %path.display(),
            %error,
            "the prepared update repair directory could not be removed"
        ),
    }
}
