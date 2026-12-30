//! The sessions collection: `POST /api/sessions` validates the body, writes one `starting` row and
//! answers 202 (ADR-0012); `GET /api/sessions` answers every row in the repository's own
//! order together with the machine's network default (ADR-0017); `GET /api/sessions/{id}`
//! answers one row, which is what the session screen opens with;
//! `POST /api/sessions/{id}/resume` brings a stopped (or failed) session back through the provisioner
//! and `DELETE /api/sessions/{id}` removes a session and everything it owns.
//!
//! There is no prompt, abort or steer: typing reaches a session through its terminal's one WebSocket
//! (ADR-0138), and the turn the server used to run has no producer (ADR-0147).
//!
//!
//! The body is parsed by hand rather than through `axum::Json<T>`: that extractor rejects a bad
//! body with its own `text/plain` answer, which would break ADR-0008's envelope on exactly the
//! 422 path this endpoint exists to get right. The handler also never holds the database's
//! `MutexGuard` across an `.await`; the lock scope is one synchronous block, and the compiler
//! enforces it because a guard is not `Send`.

use std::sync::PoisonError;

use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::clock;
use crate::git::backup::Backups;
use crate::git::worktree::{GitError, Refusal, Worktree};
use crate::http::app::AppState;
use crate::http::error::{ApiError, internal};
use crate::key;
use crate::state::sessions::activity;
use crate::state::sessions::state::{StateError, Trigger};
use crate::state::sessions::{NewSession, RepoError, Session, Status};

/// The header a create's idempotency key travels in.
const KEY_HEADER: &str = "idempotency-key";

/// What a resume is refused with. The transition table has exactly two `resume` rows — from `stopped`
/// and from `error` — so those are the two states that accept one.
const NOT_RESUMABLE: &str =
    "the session is neither stopped nor in error, so there is nothing to resume";

/// What a delete is refused with when the table has no delete row for the row's state.
///
/// The table's row is `any + delete`, so today this sentence is unreachable; it exists because a
/// refusal must answer *something*, and a code derived from the state is the family's rule
/// (ADR-0019) rather than a panic on a path a future row could open.
const NOT_DELETABLE: &str = "the session is in a state that cannot be deleted";

/// How many characters a key may hold. Generous for a UUID, small enough that the unique column
/// cannot become a payload.
const MAX_KEY_CHARS: usize = 200;

/// The reason recorded when a create stops an idle session to free its slot (spec item 9).
///
/// The row is `stopped` with this word, which is what the Sessions screen turns into "nothing was
/// deleted, resume it to continue": an eviction is the machine making room, never data loss.
pub const EVICTED: &str = "evicted";

/// The body's fields, exactly: any other key is `unknown_field`.
const FIELDS: [&str; 4] = ["project", "model", "thinking", "network"];

const MAX_MODEL_CHARS: usize = 128;

const MAX_THINKING_CHARS: usize = 32;

/// The body of a create. `network` defaults to `false` when absent, unconditionally: the
/// config's `network_default` is the UI checkbox's default, not an API body's.
#[derive(Debug, Deserialize)]
struct CreateBody {
    project: String,
    model: String,
    thinking: String,
    #[serde(default)]
    network: bool,
}

/// Read the body as JSON, refuse an unknown field, then deserialise.
///
/// No `deny_unknown_fields`: the key-set check is here so `unknown_field` is a decision and not
/// a string match on serde's error text.
fn parse_body(bytes: &[u8]) -> Result<CreateBody, ApiError> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| ApiError::bad_body())?;
    let object = value.as_object().ok_or_else(ApiError::bad_body)?;
    if object.keys().any(|field| !FIELDS.contains(&field.as_str())) {
        return Err(ApiError::unknown_field());
    }
    serde_json::from_value(value).map_err(|_| ApiError::bad_body())
}

/// A create's or update repair's key: exactly one header value, non-empty, at most 200
/// characters, stored verbatim (the header's bytes as HTTP parsed them, with no folding or
/// normalisation).
pub(crate) fn idempotency_key(headers: &HeaderMap) -> Result<&str, ApiError> {
    let mut values = headers.get_all(KEY_HEADER).iter();
    let value = values
        .next()
        .ok_or_else(ApiError::missing_idempotency_key)?;
    if values.next().is_some() {
        return Err(ApiError::bad_idempotency_key());
    }
    let key = value
        .to_str()
        .map_err(|_| ApiError::bad_idempotency_key())?;
    if key.is_empty() {
        return Err(ApiError::missing_idempotency_key());
    }
    if key.chars().count() > MAX_KEY_CHARS {
        return Err(ApiError::bad_idempotency_key());
    }
    Ok(key)
}

/// `project` is one path segment: the rule is [`crate::projects::projects::name_is_valid`], and the sentence is this
/// route's. Whether a repository exists there is the check.
fn validate_project(project: &str) -> Result<(), ApiError> {
    if !crate::projects::projects::name_is_valid(project) {
        return Err(ApiError::bad_project());
    }
    Ok(())
}

/// `model` is 1–128 characters of letters, digits, `.`, `:`, `/` and `-`. No list of models is
/// invented here: pi's real values are that story's.
fn validate_model(model: &str) -> Result<(), ApiError> {
    if model.is_empty()
        || model.chars().count() > MAX_MODEL_CHARS
        || !model.bytes().all(is_model_byte)
    {
        return Err(ApiError::bad_model());
    }
    Ok(())
}

fn is_model_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b':' | b'/' | b'-')
}

/// `thinking` is 1–32 lowercase letters, digits, `_` and `-`, starting with a letter. No list of
/// levels is invented here either.
fn validate_thinking(thinking: &str) -> Result<(), ApiError> {
    let starts_with_letter = thinking
        .bytes()
        .next()
        .is_some_and(|byte| byte.is_ascii_lowercase());
    if !starts_with_letter
        || thinking.chars().count() > MAX_THINKING_CHARS
        || !thinking.bytes().all(is_thinking_byte)
    {
        return Err(ApiError::bad_thinking());
    }
    Ok(())
}

fn is_thinking_byte(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-')
}

/// The refusal a create whose `model` names a provider this machine cannot serve gets, or `None`.
///
/// A model string may name its provider as `<provider>/<model>` — the pair `agent::seed` splits into pi's
/// `defaultProvider` and `defaultModel` — and pi then resolves the model from that provider's catalog inside the
/// session, with the base URL and the dummy key `key::models` wrote. A provider this build does not forward to, or
/// one this machine holds no key for, is therefore a session whose first prompt fails inside a container, where
/// the operator sees a status line and not which key was missing. So it is refused here, before a row exists, and
/// the sentence names the command that fixes it.
///
/// **A bare model id is allowed**, whatever it names: pi's bundled catalog is the only list of model ids this build
/// has, and the quick start's `claude-sonnet-4.5` names no provider at all. **Bare is `agent::seed`'s rule, one
/// spelling for both callers**: a model with no `/`, or with an empty half, is bare — `google/` and `/model` name no
/// provider either, so neither is a claim about this machine's providers and `seed` writes both as a bare
/// `defaultModel`. Only a model with two non-empty halves is checked.
///
/// The key store is read only when the model names a provider, so a bare id's create does not touch the file.
fn model_provider_refusal(state: &AppState, model: &str) -> Option<ApiError> {
    let (named, rest) = model.split_once('/')?;
    if named.is_empty() || rest.is_empty() {
        return None;
    }
    let Some(provider) = key::provider(named) else {
        return Some(ApiError::unknown_model_provider(named));
    };
    let store = key::Store::from_data_root(&state.config.data_root);
    match store.load() {
        Ok(secrets) if secrets.providers.contains_key(provider.id) => None,
        Ok(_) => Some(ApiError::provider_without_key(provider.id)),
        // A key file this machine cannot read is not "no key": the operator may well hold one. The sessions list
        // answers `internal` for the same reason, and `internal` logs the operation and the error once.
        Err(error) => Some(internal("keys", error)),
    }
}

/// A create's decisions in their fixed order: body shape and unknown field (`parse_body`), the
/// key, then project, model, thinking (ADR-0012). Pinned by `the_precedence_is_...` below,
/// because an order that is not written down is an order that changes when the code moves.
fn request_parts<'a>(
    headers: &'a HeaderMap,
    body: &[u8],
) -> Result<(CreateBody, &'a str), ApiError> {
    let parsed = parse_body(body)?;
    let key = idempotency_key(headers)?;
    validate_project(&parsed.project)?;
    validate_model(&parsed.model)?;
    validate_thinking(&parsed.thinking)?;
    Ok((parsed, key))
}

/// What a create or an update repair inserts, after the route's own request validation and
/// machine refusals: the row's fields and the optional base commit a repair carries.
///
/// One value rather than six arguments, so `POST /api/sessions` and `POST /api/update/repair`
/// travel through the same lookup, cap, eviction and insert path and cannot drift.
#[derive(Debug, Clone)]
pub(crate) struct SessionSpec {
    pub project: String,
    pub model: String,
    pub thinking: String,
    pub network: bool,
    pub base_commit: Option<String>,
}

/// The machine's own refusals before a create's project read, in their one order: the drain, the
/// disk floor and the model provider. Shared with the update repair route so a draining, full or
/// unserved machine answers both starts the same way.
pub(crate) async fn machine_refusal(state: &AppState, model: &str) -> Option<ApiError> {
    if state.drain.is_draining() {
        Some(ApiError::draining())
    } else if let Some(floor) = crate::http::disk::refusal(state).await {
        Some(floor)
    } else {
        model_provider_refusal(state, model)
    }
}

/// The row on the wire plus the one key the table does not have: where its event stream will be
/// served. Flattening `Session` is what keeps the body the row rather than a hand-built
/// copy of it.
#[derive(Debug, Serialize)]
pub struct CreatedSession {
    #[serde(flatten)]
    session: Session,
    events: String,
}

impl CreatedSession {
    fn of(session: Session) -> Self {
        Self {
            events: format!("/api/sessions/{}/events", session.id),
            session,
        }
    }
}

/// Answer a create: 202, `Location`, and the row plus `events`.
///
/// The body arrives as a `Result` because the `Bytes` extractor's rejection is otherwise axum's
/// `text/plain` answer, outside ADR-0008's envelope.
pub async fn create(
    state: &AppState,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let body = match body {
        Ok(body) => body,
        // Every rejection — a body hyper could not buffer, or one over axum's 2 MiB default — is
        // `bad_body`. There is no 413 code and no configured limit, and a refusal that carries a
        // code is more use to a client than a bodiless plain-text 413 (ADR-0008, ADR-0012).
        Err(_) => return ApiError::bad_body().into_response(),
    };
    let (parsed, key) = match request_parts(&headers, &body) {
        Ok(parts) => parts,
        Err(error) => return error.into_response(),
    };
    // The project's refusals are read here, on the request path, and *answered* only where the create
    // would write a row: a retry of an idempotency key creates nothing and is answered from the
    // row it already has, and a refused create must not evict an idle session on its way to saying no.
    //
    // The drain's refusal rides the same road and for the same two reasons, and it is decided
    // *instead of* the project's read: a draining machine starts nothing whatever the project looks like, so
    // the git questions are not worth asking. `create_locked` raises it after the key's lookup, so a retry
    // still answers its own row.
    //
    // the disk floor is the second of that family and the same kind of fact — the *machine's*, not the
    // session's — so it is asked next, and again instead of the project's read: a full machine needs no `git`
    // process to answer itself. In the same order the resume asks it, and for the same reason.
    //
    // The model's provider is the third, and it is asked before the project's read for the disk floor's reason:
    // the key store is one file and the project's answer is a `git` child, and no repository can make a provider
    // this machine holds no key for servable.
    let refusal = match machine_refusal(state, &parsed.model).await {
        Some(refusal) => Some(refusal),
        None => refuse_project(state, &parsed.project).await,
    };
    let spec = SessionSpec {
        project: parsed.project,
        model: parsed.model,
        thinking: parsed.thinking,
        network: parsed.network,
        base_commit: None,
    };
    match slot_for(state, &spec, key, refusal, None).await {
        Ok((session, inserted)) => hand_off(state, session, inserted, true).await,
        Err(error) => error.into_response(),
    }
}

/// The handoff after a create or repair wrote its row: build the 202 first, then take the day's
/// backup and spawn the provisioner — only when this call inserted the row.
///
/// The answer is built from the `starting` row this call wrote, and only then does the
/// provisioner get the session on another task — so the 202 can never wait for a step, and the
/// body can never show a state a step has already moved past. A retry of the same key inserts
/// nothing and is answered from the row it already has, so one session is provisioned once.
pub(crate) async fn hand_off(
    state: &AppState,
    session: Session,
    inserted: bool,
    record_device_notice: bool,
) -> Response {
    let response = created(session.clone());
    if inserted {
        // Spec item 1's `project_backup`: the day's bundle is taken **before** the session can
        // touch the repository, because the whole point of the recovery point is that it predates
        // the agent. It is awaited rather than spawned so that ordering is a fact, and it is
        // awaited *here* rather than on the request's first line so a retry, a refusal and a
        // full machine do not pay for it.
        back_up(state, &session.project).await;
        let provisioner = state.provisioner();
        let provisioner = if record_device_notice {
            provisioner.with_device_notice()
        } else {
            provisioner
        };
        provisioner.spawn(session);
    }
    response
}

/// Take today's bundle of the project's repository, if this machine keeps one and has not today.
///
/// Spec item 1's `project_backup` is a safety net under the shared repository: several sessions work in
/// one checkout's branches, so an agent that damages it damages every session's base. The bundle is taken
/// once per project per day, on the host, before the session that first needs it can run.
///
/// **Every failure is logged and swallowed.** The story says so — "failure to create a bundle is logged
/// and does not block session creation" — and the alternative would be a machine whose disk is full
/// refusing to start work, which turns a safety net into an outage. The repository is
/// `<projects_root>/<project>` whatever backend this run uses: the bundle is of the host checkout, which
/// is where every session's branch lives.
async fn back_up(state: &AppState, project: &str) {
    if !state.config.project_backup {
        return;
    }
    let backups = Backups::new(&state.config.data_root);
    let repository = crate::git::worktree::repository_of(&state.config.projects_root, project);
    let project = project.to_string();
    let named = project.clone();
    // On a blocking task for the reason the project's refusals are: a bundle is a subprocess, and a
    // create's request path must not park a runtime worker on one.
    let taken =
        tokio::task::spawn_blocking(move || backups.take(&repository, &named, clock::unix_now()))
            .await;
    match taken {
        Ok(Ok(Some(bundle))) => tracing::info!(
            target: "holosmith::http::sessions",
            project = %project,
            bundle = %bundle.display(),
            "took the day's project bundle"
        ),
        Ok(Ok(None)) => {}
        Ok(Err(error)) => tracing::warn!(
            target: "holosmith::http::sessions",
            project = %project,
            %error,
            "the project's backups are not up to date; the session is created anyway"
        ),
        Err(error) => tracing::warn!(
            target: "holosmith::http::sessions",
            project = %project,
            %error,
            "the backup task did not run; the session is created anyway"
        ),
    }
}

/// The project's refusal rules, read before the create writes anything.
///
/// The read is two filesystem questions and one `git config`, and it runs on a blocking task: a create's
/// request path must not park a runtime worker on a subprocess, which is the same rule the worktree's
/// git reads follow (ADR-0029).
///
/// `None` means the project may be mounted — or that this run's backend mounts no repository at all,
/// which is the stub's answer (`Backends::refuse`). A `Some` is the envelope the create answers **if** it
/// would otherwise write a row, so a retry of a key that already names a session, and a create that
/// finds the machine full, are unaffected.
pub(crate) async fn refuse_project(state: &AppState, project: &str) -> Option<ApiError> {
    let backend = state.backend.clone();
    let project = project.to_string();
    match tokio::task::spawn_blocking(move || backend.refuse_project(&project)).await {
        Ok(Ok(())) => None,
        Ok(Err(refusal)) => Some(refusal_error(refusal)),
        // A task that panicked or was cancelled has said nothing about the project, and `internal` is
        // what logs the operation and the error once (ADR-0012).
        Err(error) => Some(internal("refuse_project", error)),
    }
}

/// The envelope a [`Refusal`] is answered with.
///
/// A repository git could not read is not something the operator can fix from the phone: git's own words
/// go to the log, and the client gets the one sentence every unplanned failure gets (ADR-0008).
///
/// The recipe's refusal carries its own sentence, because it names the path the operator has to edit — and it is
/// the same sentence `doctor` prints, so a create and a report cannot describe one broken recipe two ways. A project's
/// own `holosmith.toml` is the one arm with a code of its own: its sentence names a line in that file, and the operator's
/// next step is an edit there rather than in the recipe.
///
/// Shared with `commands::project`, which prints the same code and sentence for a clone it refused: one
/// mapping, so what the API answers for a project and what `project add` refuses it with cannot drift.
pub fn refusal_error(refusal: Refusal) -> ApiError {
    match refusal {
        Refusal::NotADirectory => ApiError::git_not_directory(),
        Refusal::SubmodulesPresent => ApiError::submodules_present(),
        Refusal::WorktreeConfigEnabled => ApiError::worktree_config_enabled(),
        Refusal::UnusableImage(problem @ crate::projects::projectimage::Unusable::File(_)) => {
            ApiError::project_file(problem.sentence())
        }
        Refusal::UnusableImage(problem) => ApiError::unusable_image(problem.sentence()),
        // A repository git cannot read has not been checked at all, and git's words are the operator's:
        // `internal` logs the operation and the error, and the client gets ADR-0008's fixed sentence.
        Refusal::Unreadable(error) => internal("refuse_project", error),
    }
}

/// The row an idempotency key already names, if any, read under the database lock.
///
/// Shared by the update repair route, whose retry must answer its row before any refusal — a drain,
/// a report that changed, a missing project or a missing commit — and by the create's lock scope.
fn lookup_key_locked(
    repository: &crate::state::sessions::repository::SessionRepository<'_>,
    key: &str,
) -> Result<Option<Session>, ApiError> {
    repository
        .by_client_key(key)
        .map_err(|error| internal("by_client_key", error))
}

/// The row an idempotency key already names, if any.
pub(crate) fn lookup_key(state: &AppState, key: &str) -> Result<Option<Session>, ApiError> {
    let database = state
        .database
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    lookup_key_locked(&database.sessions(), key)
}

/// Reserve one session id that no row holds before a row exists, so a route that must prepare
/// files under `<data_root>/sessions/<id>` can do so before the insert.
pub(crate) fn allocate_id(state: &AppState) -> Result<String, ApiError> {
    let database = state
        .database
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    database
        .sessions()
        .next_id()
        .map_err(|error| internal("next_id", error))
}

/// What one attempt at the create's single lock scope found.
///
/// Three answers rather than an `Option` or a sentinel: the machine can have room (insert), the key can
/// already name a session (a retry, answered from the row it has), or it can be full (evict, then try
/// again) — and each has a different next step, which is why the handler cannot guess from a `bool`.
enum Slot {
    /// A free slot was found and the row written: this call owns provisioning it.
    Inserted(Session),
    /// The idempotency key named a session already: nothing was inserted and nothing is provisioned.
    Existing(Session),
    /// The machine runs `max_live_sessions` sessions already: no row was written.
    Full,
}

/// Insert the session, stopping the least recently active idle one while the machine is full.
///
/// The loop is the handler's and not the insert scope's: an eviction moves a row through
/// [`Transitioner::apply`](crate::state::sessions::state::Transitioner::apply), which takes the database lock
/// itself, so it cannot run inside `create_locked`'s one scope without a second way to write a state
/// (ADR-0016). Each successful eviction strictly lowers the live count, so the loop terminates; the
/// bound is there for a create racing another create, where the honest answer is the refusal rather
/// than a wait that has no end.
///
pub(crate) async fn slot_for(
    state: &AppState,
    spec: &SessionSpec,
    key: &str,
    refusal: Option<ApiError>,
    prepared_id: Option<&str>,
) -> Result<(Session, bool), ApiError> {
    // `saturating_add`, not `+ 1`: the bound is a safety net, and an arithmetic panic in a request
    // path for a number nobody can reach is still a panic waiting for a 32-bit build.
    let bound = usize::try_from(state.config.max_live_sessions)
        .unwrap_or(usize::MAX)
        .saturating_add(1);
    for _ in 0..bound {
        match create_locked(state, spec, key, refusal.as_ref(), prepared_id)? {
            Slot::Inserted(session) => return Ok((session, true)),
            Slot::Existing(session) => return Ok((session, false)),
            Slot::Full => {
                if !evict_one(state).await {
                    return Err(ApiError::cap_without_idle());
                }
            }
        }
    }
    // Every attempt evicted and the machine was still full: only two creates racing each other can
    // reach this, and `cap_without_idle` is the answer a client can act on.
    Err(ApiError::cap_without_idle())
}

/// Make a slot for a resume: stop the least recently active idle session while the machine is at the cap.
///
/// [`slot_for`]'s loop with [`slot_for`]'s reasons (ADR-0024, ADR-0154): each eviction moves one `idle` row to
/// `stopped`, so the live count strictly falls and the loop terminates, and the bound — `max_live_sessions + 1`
/// attempts — is for a resume racing another request that takes each slot this call frees, where the honest
/// answer is the cap's refusal rather than a wait with no end.
///
/// **One eviction is one slot, and the target is guarded by its state alone.** Nothing here skips the row being
/// resumed: [`evict_one`] chooses from `idle` alone, and the handler resumes a row that is `stopped` or `error`, so
/// it can be the victim only if a concurrent resume of it finished provisioning first. That same concurrent resume is
/// the cost this loop accepts — this call can find the machine full again (`starting` is live) and have `oldest_idle`
/// hand it a third, innocent idle session, which it stops before the transition is lost and the row's state code is
/// answered. [`slot_for`]'s loop pays the same price for the same race.
async fn room_for_resume(state: &AppState) -> Result<(), ApiError> {
    let bound = usize::try_from(state.config.max_live_sessions)
        .unwrap_or(usize::MAX)
        .saturating_add(1);
    for _ in 0..bound {
        if !live_at_cap(state)? {
            return Ok(());
        }
        if !evict_one(state).await {
            return Err(ApiError::cap_without_idle());
        }
    }
    // Every attempt evicted and the machine was still full: only two requests racing each other can reach this,
    // and the cap's refusal is the answer a client can act on.
    Err(ApiError::cap_without_idle())
}

/// Stop the least recently active idle session to free a slot, and say whether one was stopped.
///
/// The row moves before the container (ADR-0020) with the reason [`EVICTED`], and the backend's stop
/// is best effort: the slot is free either way, and a container that outlives a `stopped` row is
/// something the operator can still delete. Nothing else about the session is touched — its events,
/// its worktree path and its history are what a stop leaves alone (spec item 9).
///
/// `false` means no slot was freed: nothing was idle, or the candidate started a turn between the read
/// and the move, or the database refused. The caller answers the cap's refusal in every case, which is
/// the sentence that is still true.
async fn evict_one(state: &AppState) -> bool {
    let candidate = {
        let database = state
            .database
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match database.sessions().oldest_idle() {
            Ok(Some(session)) => session,
            Ok(None) => {
                tracing::debug!(
                    target: "holosmith::http",
                    operation = "evict",
                    "the machine is full and no session is idle"
                );
                return false;
            }
            Err(error) => {
                tracing::error!(
                    target: "holosmith::http",
                    operation = "oldest_idle",
                    %error,
                    "the eviction candidate could not be read"
                );
                return false;
            }
        }
    };
    match state
        .transitioner()
        .apply(&candidate.id, Trigger::Evict, Some(EVICTED))
        .await
    {
        Ok(_) => {}
        // The row is `stopped` and only the report of it was lost (a process on its way down), so the
        // container must still be stopped.
        Err(StateError::Unreported(_)) => {}
        Err(error) => {
            // `Illegal` here is the ordinary race — the session was prompted between the read and the
            // move — and a repository failure is the database's. Both answer the same way.
            tracing::info!(
                target: "holosmith::http",
                session = %candidate.id,
                %error,
                "the eviction did not happen"
            );
            return false;
        }
    }
    // The row is `stopped`, which is what frees the slot, so the create must not wait for the
    // container: spec item 7's rule (an answer never waits for container work) applies here exactly
    // as it does to provisioning. The order still holds — the row moved first — and the stop is best
    // effort in a task of its own, like the sweeper's stop, with the same "a container that
    // outlived its row is still deletable" reason.
    // The stopper, not the backend: spec item 6's flag is written before the stop, so the exit this
    // produces reads as one we asked for.
    let stopping = state.stopper();
    let victim = candidate.clone();
    tokio::spawn(async move {
        if let Err(error) = stopping.stop(&victim).await {
            tracing::warn!(
                target: "holosmith::http",
                session = %victim.id,
                %error,
                "the evicted session's backend was not stopped"
            );
        }
    });
    tracing::info!(
        target: "holosmith::http",
        session = %candidate.id,
        "evicted the least recently active idle session"
    );
    true
}
/// The one lock scope: lookup, the project's refusals, cap count and insert, with no `.await` inside so
/// the guard cannot outlive a synchronous statement. `live_count` and `create` share it, so two creates
/// cannot both see a free slot (ADR-0012).
///
/// `Slot::Existing` means the idempotency key already named a session; `Slot::Full` means the caller
/// may evict one and try again. `refusal` is the project's answer, read before the lock: it is
/// raised between the key's lookup and the cap, because a create that cannot run must answer its own
/// refusal rather than stop somebody else's session to make room for work that will not happen.
fn create_locked(
    state: &AppState,
    spec: &SessionSpec,
    key: &str,
    refusal: Option<&ApiError>,
    prepared_id: Option<&str>,
) -> Result<Slot, ApiError> {
    let database = state
        .database
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let repository = database.sessions();
    // The lookup runs before the cap: a retry whose first attempt filled the last slot must get
    // its own session, not 409 — and, must not evict a session on the way to finding
    // out it already had one.
    if let Some(existing) = lookup_key_locked(&repository, key)? {
        return Ok(Slot::Existing(existing));
    }
    if let Some(refusal) = refusal {
        return Err(refusal.clone());
    }
    let live = repository
        .live_count()
        .map_err(|error| internal("live_count", error))?;
    if live >= u64::from(state.config.max_live_sessions) {
        return Ok(Slot::Full);
    }
    let new = NewSession {
        project: spec.project.clone(),
        model: spec.model.clone(),
        thinking: spec.thinking.clone(),
        network: spec.network,
        client_key: Some(key.to_string()),
        base_commit: spec.base_commit.clone(),
    };
    let inserted = match prepared_id {
        Some(id) => repository.create_with_id(id, &new, clock::unix_now()),
        None => repository.create(&new, clock::unix_now()),
    };
    match inserted {
        Ok(session) => Ok(Slot::Inserted(session)),
        Err(RepoError::DuplicateClientKey) => match lookup_key_locked(&repository, key) {
            Ok(Some(winner)) => Ok(Slot::Existing(winner)),
            Ok(None) => {
                // The insert said the key exists and the re-read says it does not; a retry must
                // never see an error for a race it cannot fix, so this is not a client error.
                tracing::error!(
                    target: "holosmith::http",
                    operation = "create",
                    "a duplicate client key answered no session"
                );
                Err(ApiError::internal())
            }
            Err(error) => Err(error),
        },
        Err(error) => Err(internal("create", error)),
    }
}

pub(crate) fn created(session: Session) -> Response {
    let location = format!("/api/sessions/{}", session.id);
    let mut response = (StatusCode::ACCEPTED, Json(CreatedSession::of(session))).into_response();
    response.headers_mut().insert(
        header::LOCATION,
        HeaderValue::from_str(&location).expect("a session id is a valid header value"),
    );
    response
}

/// The list's body: every row in the repository's own order, plus the machine settings the screen needs to draw
/// itself.
///
/// `network_default` rides here rather than on `/api/health` because that payload is pinned at five
/// keys (ADR-0009) and because the screen needs both answers to draw itself: one round trip, no new
/// endpoint (ADR-0017). The elements are the `Session` row itself, so the list cannot drift from the
/// create's answer.
///
/// `stopped_ttl_days` is the second such setting, and it is here for exactly the same reason (, spec item
/// 15): a stopped row shows the days it has left, the *number* is the machine's rather than the row's, and the
/// screen has no other way to learn it. It is one number and not an `expires_at` per row, because the row
/// already carries `stopped_at`: the client adds the two and compares them with its own clock, which is the
/// only clock that can draw a countdown.
///
/// `providers` and `default_provider` are the third and fourth, for the same one-round-trip reason: the
/// new-session form prefills its model with a provider this machine has a key for, and a machine with no key has
/// to say `holosmith key set <provider>` rather than start a session pi cannot resolve a model for (ADR-0093).
/// **The ids only** — never a value, a length, or a prefix of one. The answer is drawn by a browser, and a key is
/// the one thing that may not travel with it. `providers` is in the provider table's order, which is what makes
/// "the first provider this machine has" a stable answer, and `default_provider` is the table's first row
/// ([`crate::key::default_provider`]): it is present so the app never spells that id itself.
#[derive(Debug, Serialize)]
pub struct SessionList {
    sessions: Vec<Session>,
    network_default: bool,
    stopped_ttl_days: u64,
    providers: Vec<&'static str>,
    default_provider: &'static str,
}

/// Answer `GET /api/sessions`: 200 and the collection, or the ADR-0008 envelope.
///
/// A read-only route, so the guards apply with nothing added here (ADR-0010).
pub async fn list(state: &AppState) -> Response {
    match list_locked(state) {
        Ok(list) => Json(list).into_response(),
        Err(error) => error.into_response(),
    }
}

/// The one lock scope the list has: no `.await` inside it, so the guard cannot outlive a statement.
///
/// No filter and no paging: the repository's state filter has no caller yet and a later change owns paging,
/// so the answer is the order `list(None)` already returns (`last_active_at DESC, id ASC`).
///
/// The key store is read here, before the database's lock is taken, and on every answer rather than cached: a
/// `key set` between two list reads has to show, and a cached copy would be a second source of truth for the file
/// whose whole job is being the only place a key lives. A store this machine cannot read is `internal` rather than
/// an empty `providers`, because an empty list means "run `key set`" and the operator's key file would then be a
/// sentence telling them to store a key they already have.
fn list_locked(state: &AppState) -> Result<SessionList, ApiError> {
    let store = key::Store::from_data_root(&state.config.data_root);
    let secrets = store.load().map_err(|error| internal("keys", error))?;
    let providers: Vec<&'static str> = key::PROVIDERS
        .iter()
        .filter(|provider| secrets.providers.contains_key(provider.id))
        .map(|provider| provider.id)
        .collect();
    let database = state
        .database
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let sessions = database
        .sessions()
        .list(None)
        .map_err(|error| internal("list", error))?;
    Ok(SessionList {
        sessions,
        network_default: state.config.network_default,
        stopped_ttl_days: state.config.stopped_ttl_days,
        providers,
        default_provider: key::default_provider(),
    })
}

/// Answer `GET /api/sessions/{id}`: 200 and that row, or ADR-0008's envelope.
///
/// The session screen opens with this and nothing else: the list's elements are the row, so the one
/// row is the same body, and the stream the screen then opens is a path the page spells itself
/// (ADR-0018). An unknown id is `not_found`, which is also what the stream answers for one.
///
/// A read-only route, so the guards apply with nothing added here (ADR-0010).
pub async fn one(state: &AppState, id: &str) -> Response {
    match one_locked(state, id) {
        Ok(Some(session)) => Json(session).into_response(),
        Ok(None) => ApiError::unknown_session().into_response(),
        Err(error) => error.into_response(),
    }
}

/// The one lock scope this answer has, for the same reason the list has one: no `.await` inside it.
fn one_locked(state: &AppState, id: &str) -> Result<Option<Session>, ApiError> {
    let database = state
        .database
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    database
        .sessions()
        .get(id)
        .map_err(|error| internal("get", error))
}

/// Answer `POST /api/sessions/{id}/device-notice/ack`: clear the notice and answer `204 No Content`, or ADR-0008's
/// `not_found` envelope for an unknown session. A session whose notice is already clear still answers `204`.
pub async fn ack_device_notice(state: &AppState, id: &str) -> Response {
    let cleared = {
        let database = state
            .database
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        database.sessions().clear_device_notice(id)
    };
    match cleared {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => ApiError::unknown_session().into_response(),
        Err(error) => internal("clear_device_notice", error).into_response(),
    }
}

/// Answer `POST /api/sessions/{id}/resume`: 202 and the row, now `starting`, or ADR-0008's envelope.
///
/// The decisions run in this order: the drain, the row (`not_found`), the state (the table's two `resume` rows
/// are `stopped` and `error`; everything else is refused with its own code), the disk floor, the project's
/// refusals (the same codes a create answers), the cap — which stops an idle session to make room — and then
/// the transition.
///
/// **The cap evicts, exactly as it does for a create** (ADR-0154, amending ADR-0022 and ADR-0024). A resume used
/// to keep the refusal, on the argument that the eviction belongs to the request that asks for a new slot. That
/// argument no longer separates the two: an operator coming back to a session asks for its slot too, so leaving the
/// resume as the one request a full machine answers with a `409` would refuse the operator's return for a slot
/// another session is holding while idle. The two requests now share one policy — the machine makes room — and
/// [`room_for_resume`] is the loop.
///
/// **Every refusal and the eviction itself happen before the transition**, which is the create's reason and one
/// of the resume's own: refusing after the row moved would leave a session `starting` with nothing provisioning
/// it, and evicting after it would stop somebody's session for a resume that then lost its own race and answered
/// `409`. Nothing has moved at any refusal point, so the row is still resumable once the reason is gone.
///
/// The provisioner does the work, as it does for a create: `stopped -> starting` is the table's, and
/// the four steps are the way back (spec item 8's resume row, item 16's "the same session id reopens
/// the pi session"). Nothing else about the session is touched — the events, the history and the
/// worktree path are what a stop left alone (spec item 15).
pub async fn resume(state: &AppState, id: &str) -> Response {
    // A resume provisions a container and starts a session, which is the thing a drain exists to prevent — so it
    // is refused first, before the row is read.
    if state.drain.is_draining() {
        return ApiError::draining().into_response();
    }
    let current = match one_locked(state, id) {
        Ok(Some(session)) => session,
        Ok(None) => return ApiError::unknown_session().into_response(),
        Err(error) => return error.into_response(),
    };
    if !matches!(current.status, Status::Stopped | Status::Error) {
        return ApiError::not_in_state(current.status, NOT_RESUMABLE).into_response();
    }
    // Spec item 14's floor, and before the project's read and the cap for the create's reasons:
    // bringing a stopped session back is *starting* work, a full machine needs no `git` process to say so, and
    // when the cap and the floor both hold the floor is the answer — a slot is not worth freeing if there is no
    // space to write in. Nothing has moved at this point, so the row is still resumable once space is freed.
    if let Some(floor) = crate::http::disk::refusal(state).await {
        return floor.into_response();
    }
    // The project's refusals are read for a resume too: a session created while its project was
    // plain would otherwise be brought back into a mount the create would have refused. Before the cap,
    // for the create's reason — a resume that cannot run must not refuse for a slot it will not take.
    if let Some(refusal) = refuse_project(state, &current.project).await {
        return refusal.into_response();
    }
    if let Err(error) = room_for_resume(state).await {
        return error.into_response();
    }
    if let Err(error) = apply_trigger(state, id, Trigger::Resume, NOT_RESUMABLE, "resume").await {
        return error.into_response();
    }
    // A resume is the operator acting on the session, so the row's activity moves with it: without
    // this, a session stopped a week ago and just resumed would sort as the least recently active
    // idle row and be evicted first. The touch is the same one a prompt and a steer make.
    activity::touch(&state.database, id);
    // The row is `starting` now, and the provisioner is spawned before the answer is built, so no
    // response waits for a step. The refetch only improves the 202's body.
    let mut starting = current;
    starting.status = Status::Starting;
    starting.status_reason = None;
    starting.stopped_at = None;
    if let Ok(Some(row)) = one_locked(state, id) {
        starting = row;
    }
    state.provisioner().spawn(starting.clone());
    (StatusCode::ACCEPTED, Json(starting)).into_response()
}

/// Move the row with `trigger`, or the refusal to answer.
///
/// The callers that use it — the resume and the delete — differ only in their trigger, the sentence a
/// refusal carries and the operation a 500 names; the four arms underneath are the same decision every
/// time. The table is the authority (ADR-0016) and the handler's earlier read only chose the fast
/// refusal, so a lost race is refused with the code of the state the row *moved to*: a client never
/// gets a 202 for a session that is not in the state the answer promised.
///
/// `Unreported` is `Ok` because the row is already right and only the report of it was lost (a process
/// on its way down); the caller's work must still run, or a `deleting` row would have nothing deleting
/// it and a `starting` one nothing provisioning it.
async fn apply_trigger(
    state: &AppState,
    id: &str,
    trigger: Trigger,
    refusal: &'static str,
    operation: &'static str,
) -> Result<(), ApiError> {
    match state.transitioner().apply(id, trigger, None).await {
        Ok(_) => Ok(()),
        Err(StateError::Unreported(_)) => Ok(()),
        Err(StateError::Illegal { .. }) => match one_locked(state, id) {
            Ok(Some(session)) => Err(ApiError::not_in_state(session.status, refusal)),
            Ok(None) => Err(ApiError::unknown_session()),
            Err(error) => Err(error),
        },
        Err(StateError::UnknownSession(_)) => Err(ApiError::unknown_session()),
        Err(error) => Err(internal(operation, error)),
    }
}

/// Whether the machine already runs the maximum number of live sessions.
///
/// Read under the same `Arc<Mutex<Database>>` the create counts under, but not in the create's one
/// scope: a resume's count, eviction and transition are separate statements, and the window between
/// them is a window two resumes can share. That is a cap that can be overrun by one, which the eviction
/// makes uninteresting; making room before the transition is what keeps a row from being stranded in
/// `starting`.
fn live_at_cap(state: &AppState) -> Result<bool, ApiError> {
    let database = state
        .database
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let live = database
        .sessions()
        .live_count()
        .map_err(|error| internal("live_count", error))?;
    Ok(live >= u64::from(state.config.max_live_sessions))
}

/// Answer `DELETE /api/sessions/{id}`: 202 and the row, now `deleting`, or ADR-0008's envelope.
///
/// The request carries nothing: no query, no flag and no body. A delete is never refused, so there is nothing for a
/// caller to say beyond "this one", and a `?force=true` that stopped being read is a query the API no longer has.
pub async fn delete(state: &AppState, id: &str) -> Response {
    match deletion(state, id).await {
        Ok(row) => (StatusCode::ACCEPTED, Json(row)).into_response(),
        Err(error) => error.into_response(),
    }
}

/// The delete flow's request half, in three steps, and the order is the decision (ADR-0023):
///
/// 1. **The row** (`not_found`), and whether it is already `deleting`. A repeat request for a row in
///    that state answers 202 and re-runs the removal, which is how a removal that failed half way is
///    retried; a request after the row is gone is `not_found`. Both are deterministic on the row a
///    client can see.
/// 2. **The transition** (`any + delete → deleting`), the answer, and then the removal off the
///    request's task. From here the client has a `deleting` row and the 202 never waits for a
///    `docker rm`.
/// 3. **The archive and the teardown**, which are the background task's ([`crate::git::deleter`]).
///
/// **Nothing here can refuse a delete for the work it destroys.** The flow used to take a WIP snapshot first and
/// answer `409 unsaved_work` when it failed; that is gone, and with it the question. A worktree that is not there, a
/// worktree that is dirty, a branch with commits no target has and a repository git cannot read are all answers the
/// teardown meets after this function has answered — with the archive's warn line and the removal's own log, never
/// with a refusal. What the operator confirms in the app is the whole of the warning: the second dialog names the
/// commits when there are any, and the first says the worktree goes.
///
/// A delete has no turn to end first: nothing produces `running` any more (ADR-0147), and the agent's own
/// work is on the terminal it is attached to.
///
/// A `deleting` row is the one state no other request in this file accepts, so a delete cannot race a
/// resume: that is refused with `409 session_deleting`.
pub(crate) async fn deletion(state: &AppState, id: &str) -> Result<Session, ApiError> {
    let current = match one_locked(state, id) {
        Ok(Some(row)) => row,
        Ok(None) => return Err(ApiError::unknown_session()),
        Err(error) => return Err(error),
    };
    if current.status == Status::Deleting {
        // Already asked, not yet removed: answer the row the client can see and give the removal
        // another run. No second event — the point of no return was crossed by the request that moved
        // the row here.
        state.deleter().spawn(current.clone());
        return Ok(current);
    }
    complete_deletion(state, current, Trigger::Delete).await
}

/// The delete flow's **second half**, from a row nobody's turn is running to the spawned removal: the transition
/// into `deleting`, the answer, and the task.
///
/// One function because there are two callers and they must not be two flows (spec item 15): the operator's
/// request ([`deletion`]) and the stopped-session expiry's daily job ([`crate::session_host::expiry`]). The removal itself —
/// the archive, the key, the backend's resources, the row and its event log
/// ([`Deleter::remove`](crate::git::deleter::Deleter::remove)) and the closing of the session's streams — is
/// [`crate::git::deleter`]'s, so a second implementation would be the same promises written twice, and the day they
/// disagreed one of them would be wrong.
///
/// `trigger` is the only thing the two callers do not share, and it is the difference between a request and a
/// policy: [`Trigger::Delete`] admits any row, while [`Trigger::Expire`] admits `stopped` only — so a row the operator resumed in the window
/// is refused by the table rather than removed under them (ADR-0016, ADR-0070).
///
/// **A delete has no refusal of its own.** The only `Err` this can answer is the table's (a row that left the
/// state the caller read it in) and a database failure; "the work could not be saved" is not among them, because
/// nothing is saved.
pub(crate) async fn complete_deletion(
    state: &AppState,
    current: Session,
    trigger: Trigger,
) -> Result<Session, ApiError> {
    let id = current.id.as_str();
    apply_trigger(state, id, trigger, NOT_DELETABLE, trigger.as_str()).await?;
    // `deleting` now, and the removal runs off this task: the answer is the row as the table has
    // just written it, and the refetch only makes sure nothing about it is stale.
    let mut deleting = current.clone();
    deleting.status = Status::Deleting;
    deleting.status_reason = None;
    if let Ok(Some(row)) = one_locked(state, id) {
        deleting = row;
    }
    state.deleter().spawn(deleting.clone());
    Ok(deleting)
}

/// The local branches the delete's read checks the session's commits against, in the order it asks them.
///
/// Two names and deliberately **not** `[merge] targets`: the second dialog warns about work that is about to be
/// destroyed, and `main`/`master` are the two mainline names a delete can assume on any repository. The configured
/// merge targets are a merge's policy and this read does not consult them (ADR-0190).
const MAIN_BRANCHES: [&str; 2] = ["main", "master"];

/// Answer `GET /api/sessions/{id}/commits`: `{"ahead": <n>, "unmerged": <n>}`, the two counts the delete sheet's
/// second dialog reads.
///
/// **Two numbers, one repository read, and not `GET …/changes`.** The sheet asks this before it enables *Delete
/// session*, so it must be cheap and it must not refuse: `…/changes` runs `merge-tree`, the full diff and the file
/// list, and every one of those can fail for a reason that has nothing to do with deleting (a target that moved, a
/// checkout that is somewhere else). This route asks its questions of one repository and answers them.
///
/// `ahead` is `Worktree::ahead` — `git rev-list --count <base_commit>..agent/<id>` — which is what the Changes sheet
/// publishes: every commit the branch has that its base does not, whatever a target holds. `unmerged` is how many of
/// those no existing local `main` or `master` holds, and it is the number the dialog draws and warns about: a session
/// whose work has already landed in a target is deleted after one confirmation, because the branch's commits being
/// ahead of base is not the same fact as work that would be lost.
///
/// **The minimum across the existing targets is the answer, and zero short-circuits**: one mainline branch that holds
/// the commits is enough. A repository with **neither** branch falls back to `unmerged = ahead` — there is no target
/// the work could have landed in, so the warning stays — and every existing target is asked through
/// [`Worktree::has_branch`], so a name the repository does not have is not a count against it.
///
/// **Strict ancestry, and no fetch.** A squash merge or a cherry-pick writes new commit ids, so the session's commits
/// are not reachable from the target and still warn; the target holds the work but not these commits. Nothing here
/// fetches, so a commit landed on a remote's `main` that this repository has not pulled counts as unmerged.
///
/// **Every way the question cannot be asked answers zero.** No `base_commit` (a provision that never made a worktree)
/// and no branch are not failures — a session with no branch has no commits of its own, and the answer is the zero a
/// branch at its base gets — so they answer `0` and say nothing. A repository git cannot read, or a task that did not
/// finish, answers `0` with one `warn` line, because those two are failures and the line is where a reader learns the
/// difference. Zero is what the sheet reads as "no second dialog" either way: a delete is never refused, so a
/// repository that cannot answer must not leave the sheet's button disabled for ever.
pub async fn commits(state: &AppState, id: &str) -> Response {
    let session = match one_locked(state, id) {
        Ok(Some(row)) => row,
        Ok(None) => return ApiError::unknown_session().into_response(),
        Err(error) => return error.into_response(),
    };
    let Some(base) = session.base_commit.clone() else {
        return Json(Commits::none()).into_response();
    };
    let worktree = Worktree::of(&state.config.projects_root, &session.project, &session.id);
    let counted = tokio::task::spawn_blocking(move || -> Result<Commits, GitError> {
        // A branch that is not there has no commits of its own, and `ahead` would be a git failure rather than the
        // zero that fact is.
        if worktree.branch_head()?.is_none() {
            return Ok(Commits::none());
        }
        let ahead = worktree.ahead(&base)?;
        let mut unmerged: Option<u64> = None;
        for target in MAIN_BRANCHES {
            if !worktree.has_branch(target)? {
                continue;
            }
            let count = worktree.unmerged(&base, target)?;
            if count == 0 {
                unmerged = Some(0);
                break;
            }
            unmerged = Some(unmerged.map_or(count, |least| least.min(count)));
        }
        Ok(Commits {
            ahead,
            unmerged: unmerged.unwrap_or(ahead),
        })
    })
    .await;
    match counted {
        Ok(Ok(commits)) => Json(commits).into_response(),
        Ok(Err(error)) => {
            tracing::warn!(
                target: "holosmith::http::sessions",
                session = %session.id,
                %error,
                "the repository could not count the session's commits, so the delete sheet is told zero"
            );
            Json(Commits::none()).into_response()
        }
        // A task that panicked has said nothing about the repository, and the sheet still needs an answer.
        Err(error) => {
            tracing::warn!(
                target: "holosmith::http::sessions",
                session = %session.id,
                %error,
                "counting the session's commits did not finish, so the delete sheet is told zero"
            );
            Json(Commits::none()).into_response()
        }
    }
}

/// The delete sheet's two facts: how many commits the session's branch has that its base does not, and how many of
/// them no existing local `main` or `master` holds.
#[derive(Debug, Serialize)]
pub(crate) struct Commits {
    ahead: u64,
    unmerged: u64,
}

impl Commits {
    /// Both numbers zero: the answer for a row with no base or no branch, and for a question git could not answer.
    fn none() -> Self {
        Self {
            ahead: 0,
            unmerged: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::error::{
        BAD_BODY, BAD_IDEMPOTENCY_KEY, BAD_MODEL, BAD_PROJECT, BAD_THINKING,
        MISSING_IDEMPOTENCY_KEY, UNKNOWN_FIELD,
    };

    fn body(project: &str, model: &str, thinking: &str) -> Vec<u8> {
        format!(r#"{{"project":"{project}","model":"{model}","thinking":"{thinking}"}}"#)
            .into_bytes()
    }

    fn key_headers(key: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            KEY_HEADER,
            HeaderValue::from_str(key).expect("a test key is a header value"),
        );
        headers
    }

    fn refusal<T>(result: Result<T, ApiError>) -> ApiError {
        match result {
            Ok(_) => panic!("the request was accepted"),
            Err(error) => error,
        }
    }

    fn assert_code<T>(result: Result<T, ApiError>, code: &'static str) {
        let error = refusal(result);
        assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY, "{code}");
        assert_eq!(error.body.code, code);
    }

    #[test]
    fn a_project_is_one_path_segment() {
        let longest = "a".repeat(crate::projects::projects::MAX_NAME_CHARS);
        for project in ["my.repo_2-x", "a", longest.as_str()] {
            assert!(validate_project(project).is_ok(), "{project:?}");
        }
        let too_long = "a".repeat(crate::projects::projects::MAX_NAME_CHARS + 1);
        for project in [
            "",
            ".",
            "..",
            "a/b",
            "a b",
            "proj.ect/..",
            too_long.as_str(),
        ] {
            let error = refusal(validate_project(project));
            assert_eq!(error.body.code, BAD_PROJECT, "{project:?}");
        }
    }

    #[test]
    fn a_model_is_one_model_name() {
        let longest = "a".repeat(MAX_MODEL_CHARS);
        for model in [
            "claude-sonnet-4.5",
            "openrouter/anthropic:beta",
            longest.as_str(),
        ] {
            assert!(validate_model(model).is_ok(), "{model:?}");
        }
        let too_long = "a".repeat(MAX_MODEL_CHARS + 1);
        for model in ["", "claude!", "a b", too_long.as_str()] {
            let error = refusal(validate_model(model));
            assert_eq!(error.body.code, BAD_MODEL, "{model:?}");
        }
    }

    #[test]
    fn a_thinking_level_is_a_lowercase_word_starting_with_a_letter() {
        let longest = "a".repeat(MAX_THINKING_CHARS);
        for thinking in ["high", "x", "x-high_2", longest.as_str()] {
            assert!(validate_thinking(thinking).is_ok(), "{thinking:?}");
        }
        let too_long = "a".repeat(MAX_THINKING_CHARS + 1);
        for thinking in ["", "1high", "High", "high!", too_long.as_str()] {
            let error = refusal(validate_thinking(thinking));
            assert_eq!(error.body.code, BAD_THINKING, "{thinking:?}");
        }
    }

    #[test]
    fn a_well_shaped_body_parses_and_an_absent_network_is_off() {
        let parsed = parse_body(&body("my.repo_2-x", "claude-sonnet-4.5", "high"))
            .expect("the four-field body parses");
        assert_eq!(parsed.project, "my.repo_2-x");
        assert_eq!(parsed.model, "claude-sonnet-4.5");
        assert_eq!(parsed.thinking, "high");
        assert!(!parsed.network, "an absent network is off");
        let online = parse_body(br#"{"project":"p","model":"m","thinking":"high","network":true}"#)
            .expect("the network field parses");
        assert!(online.network);
    }

    #[test]
    fn a_body_that_is_not_a_json_object_is_bad_body() {
        for text in [
            "not json",
            "",
            "[]",
            "null",
            "42",
            r#""project""#,
            r#"{"project":"p","model":"m","thinking":"high""#,
        ] {
            let error = refusal(parse_body(text.as_bytes()));
            assert_eq!(error.body.code, BAD_BODY, "{text:?}");
        }
    }

    #[test]
    fn a_body_of_the_wrong_shape_is_bad_body() {
        for text in [
            "{}",
            r#"{"project":5,"model":"m","thinking":"high"}"#,
            r#"{"project":"p","thinking":"high"}"#,
            r#"{"project":"p","model":"m","thinking":null}"#,
            r#"{"project":"p","model":"m","thinking":"high","network":"yes"}"#,
        ] {
            let error = refusal(parse_body(text.as_bytes()));
            assert_eq!(error.body.code, BAD_BODY, "{text:?}");
        }
    }

    #[test]
    fn a_body_with_a_field_the_endpoint_does_not_accept_is_unknown_field() {
        for text in [
            r#"{"project":"p","model":"m","thinking":"high","extra":1}"#,
            r#"{"project":"p","model":"m","thinking":"high","id":"x"}"#,
        ] {
            let error = refusal(parse_body(text.as_bytes()));
            assert_eq!(error.body.code, UNKNOWN_FIELD, "{text:?}");
        }
    }

    #[test]
    fn a_key_is_one_bounded_non_empty_value() {
        assert_eq!(idempotency_key(&key_headers("k")).expect("one value"), "k");
        let without_key = HeaderMap::new();
        assert_code(
            request_parts(&without_key, &body("p", "m", "high")),
            MISSING_IDEMPOTENCY_KEY,
        );
        let mut empty = HeaderMap::new();
        empty.insert(KEY_HEADER, HeaderValue::from_static(""));
        assert_code(
            request_parts(&empty, &body("p", "m", "high")),
            MISSING_IDEMPOTENCY_KEY,
        );
        let too_long = "k".repeat(MAX_KEY_CHARS + 1);
        assert_code(
            request_parts(&key_headers(&too_long), &body("p", "m", "high")),
            BAD_IDEMPOTENCY_KEY,
        );
        let mut repeated = key_headers("one");
        repeated.append(KEY_HEADER, HeaderValue::from_static("two"));
        assert_code(
            request_parts(&repeated, &body("p", "m", "high")),
            BAD_IDEMPOTENCY_KEY,
        );
        let longest = "k".repeat(MAX_KEY_CHARS);
        assert!(idempotency_key(&key_headers(&longest)).is_ok());
    }

    #[test]
    fn the_precedence_is_body_then_unknown_then_key_then_fields() {
        // Body first: `{}` is missing fields, so it is `bad_body` even with no key at all.
        assert_code(request_parts(&HeaderMap::new(), b"{}"), BAD_BODY);
        // An unknown field is decided before the missing key.
        assert_code(
            request_parts(
                &HeaderMap::new(),
                br#"{"project":"p","model":"m","thinking":"high","extra":1}"#,
            ),
            UNKNOWN_FIELD,
        );
        // The key is decided before the fields: this body's project is bad and it has no key.
        assert_code(
            request_parts(&HeaderMap::new(), &body("..", "m", "high")),
            MISSING_IDEMPOTENCY_KEY,
        );
        // The fields last.
        assert_code(
            request_parts(&key_headers("k"), &body("..", "m", "high")),
            BAD_PROJECT,
        );
    }

    #[test]
    fn the_response_is_the_row_plus_events() {
        let session = Session {
            id: "0123456789abcdef".to_string(),
            project: "holosmith".to_string(),
            model: "claude-sonnet-4.5".to_string(),
            thinking: "high".to_string(),
            worktree: String::new(),
            base_commit: None,
            status: crate::state::sessions::Status::Starting,
            status_reason: None,
            status_fetch: None,
            device_notice: None,
            client_key: Some("the-key".to_string()),
            network: false,
            created_at: 1_760_000_000,
            last_active_at: 1_760_000_000,
            stopped_at: None,
            usage_in: 0,
            usage_out: 0,
        };
        let created = CreatedSession::of(session.clone());
        let json = serde_json::to_string(&created).expect("the response serialises");
        let value: Value = serde_json::from_str(&json).expect("the response is JSON");
        let object = value.as_object().expect("the response is an object");
        assert_eq!(
            object.len(),
            18,
            "the response is the row plus one key: {json}"
        );
        assert_eq!(object["id"].as_str(), Some(session.id.as_str()));
        assert_eq!(object["status"].as_str(), Some("starting"));
        assert_eq!(object["network"].as_bool(), Some(false));
        assert_eq!(object["base_commit"].as_str(), None);
        assert_eq!(
            object["events"].as_str(),
            Some(format!("/api/sessions/{}/events", session.id).as_str())
        );
        // The row's keys keep column order, and `events` is last.
        let mut at = 0;
        for name in [
            "id",
            "project",
            "model",
            "thinking",
            "worktree",
            "base_commit",
            "status",
            "status_reason",
            "status_fetch",
            "device_notice",
            "client_key",
            "network",
            "created_at",
            "last_active_at",
            "stopped_at",
            "usage_in",
            "usage_out",
            "events",
        ] {
            let needle = format!("\"{name}\":");
            let found = json[at..]
                .find(&needle)
                .unwrap_or_else(|| panic!("{name} is missing or out of order in {json}"));
            at += found + needle.len();
        }
    }
}
