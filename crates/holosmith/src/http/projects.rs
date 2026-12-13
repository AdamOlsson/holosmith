//! The projects collection: `GET /api/projects` names the projects this machine has, and `POST /api/projects` makes
//! one.
//!
//! The app needs both. The new-session sheet's project `<select>` is filled from the projects a machine has, and until
//! this route existed that list was the names the session rows happened to carry — so a project just created, with no
//! sessions, could not be chosen. The New project sheet's press is the create, and a press that close to the field has
//! to answer where the field is.
//!
//! **The list is `holosmith project list`'s**, spelled once in [`crate::worktree::projects`]: a directory whose
//! repository one of the create's refusals would reject is not a name the form can use, so it is not in the answer.
//!
//! **The create writes a repository and nothing else**: `git init -b master`, the project's own `holosmith.toml`, and
//! one commit — [`crate::projectfile::create`]. That is what the operator's next move needs: a project the new-session
//! sheet offers, whose sessions run the base image until a recipe is written. It starts no session and spends no
//! container.
//!
//! **There is deliberately no drain refusal here**, and it is not an omission. The drain exists to stop a route that
//! provisions a container and starts a session ([`crate::http::sessions`] asks it per route rather than through a
//! guard); this route writes a directory, a file and a commit, which `holosmith project add` does with the machine
//! draining too. A refusal added here would be a second rule about a machine that is about to restart, on a request
//! that costs the restart nothing.
//!
//! The refusals, in the order the create asks them:
//!
//! | what is wrong | answer |
//! | --- | --- |
//! | the body is not `{"name": "…"}` | `422 bad_body` / `422 unknown_field` |
//! | the name is not one path segment | `422 bad_project` |
//! | this machine runs no sessions (a hub) | `403 sessions_disabled` |
//! | the machine is under its disk floor | `507 disk_floor` |
//! | something is already at `<projects_root>/<name>` | `409 project_exists` |
//!
//! **A failure after the first write removes the tree**, so the press is retryable: the two writers of a project are a
//! clone and this route, and neither leaves a half-made directory in the way of the next attempt.

use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde_json::Value;

use crate::config::Role;
use crate::http::AppState;
use crate::http::error::{ApiError, internal};
use crate::projectfile;
use crate::worktree;

/// The body's one field, and the whole of what it may carry.
const FIELDS: [&str; 1] = ["name"];

/// The projects this machine has, as `GET /api/projects` answers them, and as the app's sheet reads them back.
///
/// One key and a wrapper rather than a bare array, for [`crate::http::hosts::HostList`]'s reason: it is the shape a
/// second fact joins without moving the first, and no list route in this table answers an array of bare values.
#[derive(Debug, Serialize)]
pub struct ProjectList {
    pub projects: Vec<String>,
}

/// What a create answers with: the name, which is the string the new-session form takes.
#[derive(Debug, Serialize)]
pub struct Created {
    pub name: String,
}

/// Answer `GET /api/projects`: every project's name, in sorted order.
///
/// A read of this machine's own projects root, so a **hub answers it too**: the root is a fact about the machine, and
/// `doctor` asks a hub the same question. What a hub cannot do is make one (`403 sessions_disabled`) — and the route
/// that reads a *peer's* projects is the forwarding wildcard, which relays `/api/projects` like any other path.
pub async fn list(state: &AppState) -> Response {
    let root = state.config.projects_root.clone();
    // On a blocking task for the reason the create's refusals are: one `git config` child per project, and a request
    // path must not park a runtime worker on a subprocess (ADR-0029).
    let listing = tokio::task::spawn_blocking(move || worktree::projects(&root)).await;
    match listing {
        Ok(Ok(listing)) => {
            for (name, error) in &listing.unreadable {
                // A name git could not be asked about is still answered, and the doubt is the log's: a route has no
                // stderr and no exit status to spend, and the form is more use with the name than without it.
                tracing::warn!(
                    target: "holosmith::http::projects",
                    project = %name,
                    %error,
                    "a project could not be checked, so it is listed without a verdict"
                );
            }
            Json(ProjectList {
                projects: listing.names,
            })
            .into_response()
        }
        Ok(Err(error)) => internal("projects.list", error).into_response(),
        Err(error) => internal("projects.list", error).into_response(),
    }
}

/// Answer `POST /api/projects {"name": "…"}`: a project on `master` holding its own file, or why not.
pub async fn create(state: &AppState, body: Result<Bytes, BytesRejection>) -> Response {
    let name = match parse_body(body) {
        Ok(name) => name,
        Err(error) => return error.into_response(),
    };
    // The request's own shape first, as the create's `validate_project` does: a name that is not one path segment is
    // not a thing this machine could ever make, whatever its role or its disk.
    if !crate::projects::name_is_valid(&name) {
        return ApiError::bad_project().into_response();
    }
    // Then the machine's: a hub starts nothing, so it makes nothing to start.
    if state.config.role == Role::Hub {
        return ApiError::sessions_disabled().into_response();
    }
    if let Some(floor) = crate::http::disk::refusal(state).await {
        return floor.into_response();
    }
    // The write is one blocking task, so the two questions it asks — is the path taken, and can the project be made —
    // are asked in one place and the window between them is not a request's business.
    let root = state.config.projects_root.clone();
    let wanted = name.clone();
    let made = tokio::task::spawn_blocking(move || -> Result<(), ApiError> {
        let path = worktree::repository_of(&root, &wanted);
        // `symlink_metadata`, and not `exists`: a file, a directory and a link to nothing are all something at that
        // path, and the last two would make `git init` fail with a sentence about git rather than about the name being
        // taken. It is the check `project add` makes of its own destination.
        if std::fs::symlink_metadata(&path).is_ok() {
            return Err(ApiError::project_exists(&wanted, &path));
        }
        match projectfile::create(&root, &wanted) {
            Ok(()) => Ok(()),
            Err(error) => {
                // Nothing that was here before this call can be under this path — the check above refused one that
                // was — so the tree is this run's, and removing it is what makes the press retryable.
                if let Err(discard) = projectfile::discard(&path) {
                    tracing::warn!(
                        target: "holosmith::http::projects",
                        project = %wanted,
                        error = %discard,
                        "a project that could not be made was not removed, so it is in the way of a retry"
                    );
                }
                Err(internal("projects.create", error))
            }
        }
    })
    .await;
    match made {
        Ok(Ok(())) => (StatusCode::CREATED, Json(Created { name })).into_response(),
        Ok(Err(error)) => error.into_response(),
        // A task that panicked or was cancelled has said nothing about the project, and `internal` is what logs the
        // operation and the error once (ADR-0012).
        Err(error) => internal("projects.create", error).into_response(),
    }
}

/// Read the body as JSON and take its one field, refusing an unknown one.
///
/// By hand rather than through `axum::Json<T>`, like the create's: the extractor's own rejection is `text/plain`, and
/// this API's refusals are all ADR-0008's envelope. The key-set check is here so `unknown_field` is a decision rather
/// than a string match on serde's error text.
fn parse_body(body: Result<Bytes, BytesRejection>) -> Result<String, ApiError> {
    let body = body.map_err(|_| ApiError::bad_body())?;
    let value: Value = serde_json::from_slice(&body).map_err(|_| ApiError::bad_body())?;
    let object = value.as_object().ok_or_else(ApiError::bad_body)?;
    if object.keys().any(|field| !FIELDS.contains(&field.as_str())) {
        return Err(ApiError::unknown_field());
    }
    serde_json::from_value::<NewProject>(value)
        .map(|new| new.name)
        .map_err(|_| ApiError::bad_body())
}

/// The body, once it is known to be exactly `{"name": "…"}`.
#[derive(Debug, serde::Deserialize)]
struct NewProject {
    name: String,
}
