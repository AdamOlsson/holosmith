//! One JSON error envelope for every error that has a body (ADR-0008).
//!
//! `{"code": "<machine code>", "message": "<one human sentence>"}`. The code is a stable
//! snake_case name from the spec, never the transport status; the message may be rewritten
//! without breaking a client.

use std::borrow::Cow;
use std::fmt::Display;

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;

/// An unknown path under `/api/`.
pub const NOT_FOUND: &str = "not_found";

/// A request's query names no place in the log it can answer from.
///
/// The first query parameter this API refuses. It is the history page's `before`, and it has no safe default: "the
/// newest page" is what the stream already gave the client, so a page it cannot place is a request it cannot answer.
pub const BAD_QUERY: &str = "bad_query";

/// The `Host` header is not one this machine answers (ADR-0010).
pub const BAD_HOST: &str = "bad_host";

/// A request that changes something did not come from the control origin (ADR-0010).
///
/// Two requests, one code: a mutating route whose `Origin` is not this machine's control origin, and a terminal
/// pane's handshake, which is a `GET` and so cannot carry the two headers a mutating route carries (ADR-0138).
pub const BAD_ORIGIN: &str = "bad_origin";

/// A request that changes something is not the Holosmith client (ADR-0010).
pub const BAD_CLIENT: &str = "bad_client";

/// The tailnet user behind the request is not the configured owner (ADR-0010).
pub const BAD_OWNER: &str = "bad_owner";

/// A create's body is not a JSON object with the four accepted fields.
pub const BAD_BODY: &str = "bad_body";

/// A create's body carries a field the endpoint does not accept.
pub const UNKNOWN_FIELD: &str = "unknown_field";

/// A create did not carry an `Idempotency-Key` header.
pub const MISSING_IDEMPOTENCY_KEY: &str = "missing_idempotency_key";

/// A create's `Idempotency-Key` is not one value of at most 200 characters.
pub const BAD_IDEMPOTENCY_KEY: &str = "bad_idempotency_key";

/// A create's `project` is not one path segment.
pub const BAD_PROJECT: &str = "bad_project";

/// A create's `model` is not one model name.
pub const BAD_MODEL: &str = "bad_model";

/// A create's `thinking` is not one thinking level.
pub const BAD_THINKING: &str = "bad_thinking";

/// A create's `model` names a provider this machine cannot serve.
///
/// Two facts share one code — a provider segment this build does not forward to, and one it forwards to but this
/// machine holds no key for — for [`BAD_TARGET`]'s reason: the client's move is one (send a model string this
/// machine can serve) while the operator's next step is the sentence's. It is not [`BAD_MODEL`]'s: the model
/// string is well formed, and which providers a machine forwards to is a fact about the build and the key store
/// rather than about the request's shape. The name is the *fact* both sentences carry — the model names a provider
/// this machine does not serve — so neither sentence has to fit a word that is true of only one of them.
pub const MODEL_PROVIDER_UNSERVED: &str = "model_provider_unserved";

/// A create named a project whose `.git` is not a directory (spec item 1).
pub const GIT_NOT_DIRECTORY: &str = "git_not_directory";

/// A create named a project that has submodules (spec item 1).
pub const SUBMODULES_PRESENT: &str = "submodules_present";

/// A create named a project with `extensions.worktreeConfig` enabled (spec item 1).
pub const WORKTREE_CONFIG_ENABLED: &str = "worktree_config_enabled";

/// A create named a project whose recipe cannot become the image its sessions run.
pub const UNUSABLE_IMAGE: &str = "unusable_image";

/// A create named a project whose own `holosmith.toml` cannot be read.
///
/// A code of its own rather than [`UNUSABLE_IMAGE`]'s, because the operator's next step is that file and not the
/// recipe: an unknown key, a wrong type, an unparsable line, or a recipe path outside the project. The sentence is the
/// file's own, one `path:line:col: key: message` per problem, so the fix is one edit at one position.
pub const PROJECT_FILE: &str = "project_file";

/// A request to create a project named a name this machine already has.
///
/// `409` and not a `422`: the request's shape is right and the machine could take it on any other day — what conflicts
/// is the directory at `<projects_root>/<name>`, which may be a project, a file or a broken link.
pub const PROJECT_EXISTS: &str = "project_exists";

/// A create was refused because the machine already runs the maximum number of live sessions
///
pub const CAP_REACHED: &str = "cap_reached";

/// A create could not be completed for a reason no client can fix.
pub const INTERNAL: &str = "internal";

/// A prompt was refused because the session is still provisioning.
pub const SESSION_STARTING: &str = "session_starting";

/// A prompt was refused because a turn is already running.
pub const SESSION_RUNNING: &str = "session_running";

/// A request was refused because the session is stopped.
pub const SESSION_STOPPED: &str = "session_stopped";

/// A request was refused because the session is in `error`.
pub const SESSION_ERROR: &str = "session_error";

/// A request was refused because the session is being deleted.
pub const SESSION_DELETING: &str = "session_deleting";

/// A request the session's state refuses was answered for an `idle` session.
///
/// It was an abort's code first ("there is no turn to abort"); the abort route retired with the transcript (ADR-0147),
/// and what still answers it is a resume of a session that is already idle (ADR-0022).
pub const SESSION_IDLE: &str = "session_idle";

/// A pane was refused because the session has no live terminal to attach to (ADR-0138).
///
/// One code for four facts — the session is stopped, its agent has exited, the backend runs no containers (the
/// stub), or the machine is draining and the session was stopped with it — because the client's move is one: there
/// is nothing to type at, so resume the session and come back. The sentence says that much.
pub const NO_TERMINAL: &str = "no_terminal";

/// A `GET` on the terminal's path was not a WebSocket handshake (ADR-0138).
///
/// The code exists so the refusal stays in ADR-0008's envelope: `WebSocketUpgrade`'s own rejection is axum's
/// `text/plain`, and a second plain-text answer on a session path is the thing every other route here already
/// refuses to have.
pub const BAD_HANDSHAKE: &str = "bad_handshake";

/// Dictation is not available on this machine.
pub const DICTATION_UNAVAILABLE: &str = "dictation_unavailable";

/// A dictation hold is already active machine-wide.
pub const DICTATION_BUSY: &str = "dictation_busy";

/// The machine is draining for a restart, so it starts no new session and no new turn (, spec item 10
/// step 3).
///
/// The family's first non-4xx code, and deliberately not a `409`: a state refusal says "this session cannot take
/// that request", while this one says "this *machine* cannot take it right now, and the operator is the reason".
pub const DRAINING: &str = "draining";

/// A changes view was refused because there is no worktree to read (spec item 12).
///
/// One code for four facts — the row never recorded a worktree, the directory is gone, git no longer registers
/// it, the branch or the project's repository is gone — because the client's move is one (show the sentence)
/// while the operator's next step is the sentence's. A repository git *cannot read* is not this code: that is
/// `internal`, the project refusals' own split between a state and a machine problem.
pub const NO_WORKTREE: &str = "no_worktree";

/// A merge named a target that is not one this machine will merge into (spec item 12's rule 6).
///
/// Two facts share it — a name the `merge.targets` config does not list, and a listed name the repository has no
/// branch for — because the client's move is one (send a target this whole machine and project agree on) while the
/// operator's next step is the sentence's.
pub const BAD_TARGET: &str = "bad_target";

/// A merge named a `strategy` that is not one of spec item 12's three words.
///
/// The sibling of `bad_thinking` and `bad_model`: a field whose value is not in the contract's vocabulary is a
/// malformed request, not a state and not a machine problem.
pub const BAD_STRATEGY: &str = "bad_strategy";

/// A merge was refused because the session has uncommitted work (spec item 12's rule 1).
///
/// The spec's own word, and **not** `target_dirty`: that one is the operator's checkout, whose next step is to
/// commit or stash there, while this is the session's own worktree, whose next step is to ask the agent to
/// commit. Both are `409` and both say nothing was merged, which is what the client shows.
pub const DIRTY_WORKTREE: &str = "dirty_worktree";

/// A merge could not fast-forward because the target has moved (spec item 12's rule 2).
///
/// The spec's own word. One fact covers both shapes rule 2 and rule 4 describe: a target that is ahead of the
/// branch, and a target that advanced between the merge's read and its compare-and-swap.
pub const NOT_FAST_FORWARD: &str = "not_fast_forward";

/// A merge could not fast-forward because the checkout that holds the target has local work (rule 4).
///
/// The spec's own word. It is not the session's `dirty` (rule 1's `dirty_worktree`): this is the
/// operator's own working tree in the project checkout, and the next step is to commit or stash there.
pub const TARGET_DIRTY: &str = "target_dirty";

/// A merge found the target checked out somewhere that is not the project's own checkout.
///
/// The third answer to rule 4's two-arm question. In practice it is a session's worktree, where a container is
/// working: writing that working tree from the host would move files under a running agent, so the merge refuses
/// and says what to change.
pub const TARGET_CHECKED_OUT: &str = "target_checked_out";

/// A merge that could not reconcile two branches (spec item 12's rule 3).
///
/// The only code whose response carries a **second payload key**: rule 3 says the call returns "409 `conflict`
/// with the conflicting paths", and the envelope's message is a fixed sentence (ADR-0008), so the paths travel
/// in `conflicts` and the sentence names the next step. ADR-0052's additive `kept` on the delete's 202 is the
/// same shape one route over.
pub const CONFLICT: &str = "conflict";

/// A publish was refused because this machine's `publish.remotes` names no remote (spec item 12).
///
/// The spec's own "empty by default, so the endpoint is disabled", answered as a `403` rather than a `404`: the
/// route exists, and a `404` for a path in the table would be a lie about the table. The next step is the
/// operator's — a config key and a restart — which is exactly what a `403` says and what `not_found` cannot.
pub const PUBLISH_DISABLED: &str = "publish_disabled";

/// A publish named a remote this machine does not push to.
///
/// Two facts share it — a name `publish.remotes` does not list, and a listed name this project's repository has
/// no remote for — for the reason `bad_target` has two sentences: the client's move is one (send a remote this
/// whole machine and project agree on) while the operator's next step is the sentence's.
pub const BAD_REMOTE: &str = "bad_remote";

/// A publish named a destination git would never be allowed to write (item 12's protected names).
///
/// Item 12's own list — `main`, `master`, `release/*` — on the **destination** ref. Its own code rather than a
/// sentence on `bad_remote`, because the request's `remote` is fine and a client that showed "unknown remote"
/// for `branch: "main"` would be describing the wrong field.
pub const PROTECTED_BRANCH: &str = "protected_branch";

/// A publish named the branch this machine merges into (, item 12's "pushing the merged target branch is
/// not supported").
///
/// A second fact with its own code for the reason above: on a machine whose `[merge] targets` is `["trunk"]`, a
/// destination called `trunk` is not a protected name and is still not something the app pushes — "push it from
/// the host" is the spec's own sentence.
pub const TARGET_NOT_PUSHABLE: &str = "target_not_pushable";

/// A publish whose request did not carry `confirm: true` (item 12's `{remote, branch?, confirm:true}`).
///
/// `false` is a request that asked *not* to push, so it is a refusal rather than a no-op: a `200` for a body that
/// said no would be the one answer an operator cannot recover from. A `422` and not a `409`, because nothing
/// about the machine or the session is in the way — the client's own form is.
pub const CONFIRM_REQUIRED: &str = "confirm_required";

/// A publish the remote refused.
///
/// The remote's answer, not this build's opinion: a non-fast-forward, a stale lease, a server-side rule. This
/// build never force-pushes, so the refusal names the operator's next step (fetch, integrate, publish again)
/// and the reason git gave travels in the log.
pub const PUSH_REJECTED: &str = "push_rejected";

/// A create or a resume was refused because the data root's filesystem is below `min_free_gb` (, spec
/// item 14).
///
/// The spec names the status — "session creation and resume fail with 507 below it" — and ADR-0008 says a code
/// is never the transport status, so the code is the *fact*: a floor the machine's `min_free_gb` put there.
/// It is a word like `cap_without_idle` and `no_worktree`, and it is what a client switches on, because the
/// sentence names two numbers a client that only wants to show the sentence need not parse.
///
/// One code for both requests: a create and a resume are the two things that *start* work, the operator's next
/// step is the same for both (free some space, or lower `min_free_gb`), and item 14 gives them one sentence. The
/// code is therefore one word on one status rather than two codes whose sentences would describe one fix twice.
pub const DISK_FLOOR: &str = "disk_floor";

/// A Retrospective trigger arrived while one was already running.
pub const RETROSPECT_RUNNING: &str = "retrospect_running";

/// A Retrospective trigger hit a missing precondition (broker backend, checkout, archive, provider key or a
/// corrupt coverage ledger).
pub const RETROSPECT_UNAVAILABLE: &str = "retrospect_unavailable";

/// An update trigger arrived while the fixed updater container already exists.
pub const UPDATE_RUNNING: &str = "update_running";

/// An update trigger could not launch the updater (no broker backend or a broker refusal).
pub const UPDATE_UNAVAILABLE: &str = "update_unavailable";

/// An update repair was refused because the current update is not `failed` or `rolled_back`.
pub const UPDATE_NOT_FAILED: &str = "update_not_failed";

/// An update repair was refused because the fixed `holosmith` project is missing under `projects_root`.
pub const PROJECT_MISSING: &str = "project_missing";

/// An update repair was refused because the report names a commit the project repository does not have.
pub const UNKNOWN_COMMIT: &str = "unknown_commit";

/// The body of every error response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ErrorBody {
    pub code: &'static str,
    /// The one human sentence. Borrowed for every code whose words are fixed — which was every code until
    ///  — and owned only by a sentence that carries a measurement, so the envelope stays allocation-free
    /// for the refusals that are one literal (ADR-0068). The serialised bytes are the same either way.
    pub message: Cow<'static, str>,
    /// The paths a conflict could not merge, and `None` for every other error — skipped on the wire, so every
    /// other error's body is byte-identical to what it was before this key existed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conflicts: Option<Vec<String>>,
}

/// A status and its envelope, ready to answer with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub status: StatusCode,
    pub body: ErrorBody,
}

impl ApiError {
    pub fn new(
        status: StatusCode,
        code: &'static str,
        message: impl Into<Cow<'static, str>>,
    ) -> Self {
        Self {
            status,
            body: ErrorBody {
                code,
                message: message.into(),
                conflicts: None,
            },
        }
    }

    /// What an unknown path under `/api/` answers.
    pub fn not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, NOT_FOUND, "no such endpoint")
    }

    /// What a request naming a session the table does not hold answers.
    ///
    /// The same code — the spec names one `not_found` — and a sentence about the *request*: after a
    /// delete, `GET /api/sessions/{id}` is a route that exists and a row that does not, so answering
    /// "no such endpoint" described the wrong thing. ADR-0008 keeps the code stable and the sentence
    /// free for exactly this (the same lesson 's prompt learned from its own demo).
    pub fn unknown_session() -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            NOT_FOUND,
            "there is no session with that id",
        )
    }

    /// What a request whose query names no place in the log answers.
    ///
    /// The sentence is the caller's, for [`Self::not_in_state`]'s reason: a bad `before` and a bad
    /// `limit` are the same code and two different mistakes, and a caller reading one sentence about the
    /// other has to guess which parameter it got wrong.
    pub fn bad_query(message: &'static str) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, BAD_QUERY, message)
    }

    /// What a request whose `Host` is not in the allow-list answers.
    pub fn bad_host() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            BAD_HOST,
            "the Host header is not one this machine answers",
        )
    }

    /// What a non-`GET` request from another origin answers.
    pub fn bad_origin() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            BAD_ORIGIN,
            "a request that changes something must come from the control origin",
        )
    }

    /// The same code and status as [`Self::bad_origin`], with the sentence a pane's handshake deserves.
    ///
    /// The code is the API and the sentence is prose (ADR-0008), and the two requests are different sentences: a
    /// mutating route's caller sent the wrong `Origin` on a request that changes a row, while a pane's caller is
    /// opening a connection that writes into a terminal — the thing a cross-origin page must not be able to do, and
    /// the one check a WebSocket handshake leaves this app (ADR-0138).
    pub fn bad_origin_handshake() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            BAD_ORIGIN,
            "a terminal's pane must come from the control origin, and a WebSocket is not protected by CORS",
        )
    }

    /// The same code and status as [`Self::bad_origin`], with the sentence a dictation stream's handshake deserves.
    pub fn bad_origin_dictation() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            BAD_ORIGIN,
            "a dictation stream must come from the control origin, and a WebSocket is not protected by CORS",
        )
    }

    /// What a dictation stream handshake is refused with when dictation is unavailable.
    pub fn dictation_unavailable() -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            DICTATION_UNAVAILABLE,
            "dictation is not available on this machine",
        )
    }

    /// What a dictation stream handshake is refused with when a hold is already active.
    pub fn dictation_busy() -> Self {
        Self::new(
            StatusCode::CONFLICT,
            DICTATION_BUSY,
            "a dictation hold is already active on this machine; finish it before starting another",
        )
    }

    /// What a pane is refused with when its session has no live terminal.
    pub fn no_terminal() -> Self {
        Self::new(
            StatusCode::CONFLICT,
            NO_TERMINAL,
            "this session has no live terminal, so there is nothing for a pane to attach to; resume the session \
             and open the pane again",
        )
    }

    /// What a `GET` on the terminal's path answers when it is not a WebSocket handshake.
    pub fn bad_handshake() -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            BAD_HANDSHAKE,
            "the request is not a WebSocket handshake, so there is no pane to open",
        )
    }

    /// What a non-`GET` request without the JSON client header answers.
    pub fn bad_client() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            BAD_CLIENT,
            "a request that changes something must be the Holosmith client",
        )
    }

    /// What a request from a tailnet user who is not the owner answers.
    pub fn bad_owner() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            BAD_OWNER,
            "this tailnet user is not the configured owner",
        )
    }

    /// What a create whose body is not the expected JSON object answers.
    pub fn bad_body() -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            BAD_BODY,
            "the body must be a JSON object with `project`, `model`, `thinking` and optionally \
             `network`",
        )
    }

    /// What a create naming a field the endpoint does not accept answers.
    pub fn unknown_field() -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            UNKNOWN_FIELD,
            "the body carries a field this endpoint does not accept",
        )
    }

    /// What a create without an `Idempotency-Key` header answers.
    pub fn missing_idempotency_key() -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            MISSING_IDEMPOTENCY_KEY,
            "a create must carry an `Idempotency-Key` header",
        )
    }

    /// What a create whose `Idempotency-Key` is not one bounded value answers.
    pub fn bad_idempotency_key() -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            BAD_IDEMPOTENCY_KEY,
            "the `Idempotency-Key` header must be one value of at most 200 characters",
        )
    }

    /// What a create whose `project` is not one path segment answers.
    pub fn bad_project() -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            BAD_PROJECT,
            "`project` must be one path segment of letters, digits, `.`, `_` and `-`, at most \
             255 characters, not `.` or `..`, and not `.worktrees`, which is where the sessions' worktrees live",
        )
    }

    /// What a create whose `model` is not one model name answers.
    pub fn bad_model() -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            BAD_MODEL,
            "`model` must be 1–128 characters of letters, digits, `.`, `:`, `/` and `-`",
        )
    }

    /// What a create whose `thinking` is not one thinking level answers.
    pub fn bad_thinking() -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            BAD_THINKING,
            "`thinking` must be 1–32 lowercase letters, digits, `_` and `-`, starting with a \
             letter",
        )
    }

    /// What a create whose model names a provider this build does not forward to answers.
    ///
    /// The sentence names the command that makes a provider usable first, and the provider-free fallback second:
    /// a bare id is resolved across every provider that has a key, so recommending it first would recommend the
    /// form pi answers `status: "ambiguous"` for. The table follows the command, because `key set <provider>` needs
    /// a name to take.
    pub fn unknown_model_provider(provider: &str) -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            MODEL_PROVIDER_UNSERVED,
            format!(
                "the model names the provider \"{provider}\", which this build does not forward to: name a \
                 provider this machine has a key for with `holosmith key set <provider>` (one of {}), or send a \
                 model id with no provider at all",
                crate::key::provider_ids().join(", ")
            ),
        )
    }

    /// What a create whose model names a provider this machine has no key for answers.
    ///
    /// The sentence is the command, spelled with the provider it has to name, for the reason
    /// [`Self::unknown_model_provider`] gives: the session would otherwise start and fail its first turn
    /// inside the container, where the operator cannot see which key was missing.
    pub fn provider_without_key(provider: &str) -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            MODEL_PROVIDER_UNSERVED,
            format!(
                "the model names the provider \"{provider}\" and this machine holds no key for it: run \
                 `holosmith key set {provider}`"
            ),
        )
    }

    /// What a create naming a project whose `.git` is not a directory answers (spec item 1).
    ///
    /// A sentence each rather than one shared sentence, because the operator's next step depends on
    /// which hole was found: a checkout that is not a plain one, submodules whose hooks would live
    /// inside the mount, or a per-worktree config the agent could write. The page prints the sentence alone
    /// (`createFailure` in `web/src/copy.ts`): the story asks for an explanation, not a code.
    pub fn git_not_directory() -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            GIT_NOT_DIRECTORY,
            "the project's .git is not a directory, so it was refused: a session needs a plain \
             checkout, not a linked worktree, a submodule or a missing repository",
        )
    }

    /// What a create naming a project with submodules answers (spec item 1).
    pub fn submodules_present() -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            SUBMODULES_PRESENT,
            "the project has submodules, whose hooks would live under .git/modules inside the \
             session's mount, so it was refused",
        )
    }

    /// What a create naming a project with `extensions.worktreeConfig` answers (spec item 1).
    pub fn worktree_config_enabled() -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            WORKTREE_CONFIG_ENABLED,
            "the project enables extensions.worktreeConfig, which would let the agent write a \
             per-worktree config, so it was refused",
        )
    }

    /// What a create naming a project whose own `holosmith.toml` cannot be read answers.
    ///
    /// The sentence is [`crate::config::Problems`]': the file, the line and column of the key that broke it, and what
    /// is wrong there, with the count under it. `422` and a code of its own, because the fix is an edit in that file
    /// and `unusable_image`'s sentence would name the recipe instead.
    pub fn project_file(sentence: String) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, PROJECT_FILE, sentence)
    }

    /// What a request to create a project answers when the name is already taken.
    ///
    /// `409`: the name is one path segment and the machine would make the project any other day, so what conflicts is
    /// the state of `<projects_root>/<name>`. The sentence names the path, because "already exists" about a file or a
    /// broken link reads like a project and the operator would look for the wrong thing.
    pub fn project_exists(name: &str, path: &std::path::Path) -> Self {
        Self::new(
            StatusCode::CONFLICT,
            PROJECT_EXISTS,
            format!(
                "the project `{name}` already exists at {}: create a session in it, or remove it and press again",
                path.display()
            ),
        )
    }

    /// What a create naming a project whose recipe cannot become an image answers.
    ///
    /// The sentence is the recipe's own ([`crate::projects::projectimage::Unusable::sentence`]): it names the path, what is
    /// wrong with it, and the edit that fixes it, because the operator's next step is in that file. A project with
    /// no recipe at all is not this answer — it runs the base image — so nothing here is a refusal of a project
    /// that has not written one yet.
    pub fn unusable_image(sentence: String) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, UNUSABLE_IMAGE, sentence)
    }

    /// What a request that names a session with no worktree to read answers.
    ///
    /// The **message** is the caller's for [`Self::not_in_state`]'s reason: the four sentences describe four
    /// different next steps (resume the session, restore the project's checkout), and a caller reading one
    /// about another would have to guess which fact it hit. `409` rather than `404`: the session exists and the
    /// route exists — the thing the view would read is not there.
    pub fn no_worktree(message: &'static str) -> Self {
        Self::new(StatusCode::CONFLICT, NO_WORKTREE, message)
    }

    /// What a merge whose body is not `{target, strategy?, message?}` answers.
    ///
    /// The same code as [`Self::bad_body`] with this request's own fields: the code is the API and the sentence is
    /// prose (ADR-0008), so a client told about a create's fields would be describing the wrong request.
    pub fn bad_merge_body() -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            BAD_BODY,
            "the body must be a JSON object with a `target` string, and optionally `strategy` and `message`",
        )
    }

    /// What a merge naming a target this machine will not merge into answers (rule 6).
    ///
    /// The **message** is the caller's, like [`Self::no_worktree`]'s: a name the config does not list and a
    /// listed name the repository has no branch for are one code and two next steps.
    pub fn bad_target(message: &'static str) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, BAD_TARGET, message)
    }

    /// What a merge naming a `strategy` that is not one of the spec's three words answers.
    pub fn bad_strategy(message: &'static str) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, BAD_STRATEGY, message)
    }

    /// What a merge whose session has uncommitted work answers (rule 1).
    ///
    /// `409` and, like [`Self::target_dirty`], a sentence that says nothing was merged: the client's next step is a
    /// commit, so the refusal must not read like a machine failure.
    pub fn dirty_worktree(message: &'static str) -> Self {
        Self::new(StatusCode::CONFLICT, DIRTY_WORKTREE, message)
    }

    /// What a merge that cannot fast-forward answers (rule 2).
    pub fn not_fast_forward(message: &'static str) -> Self {
        Self::new(StatusCode::CONFLICT, NOT_FAST_FORWARD, message)
    }

    /// What a merge whose target checkout holds local work answers (rule 4).
    pub fn target_dirty(message: &'static str) -> Self {
        Self::new(StatusCode::CONFLICT, TARGET_DIRTY, message)
    }

    /// What a merge whose target is checked out outside the project's own checkout answers.
    pub fn target_checked_out(message: &'static str) -> Self {
        Self::new(StatusCode::CONFLICT, TARGET_CHECKED_OUT, message)
    }

    /// What a merge that conflicted answers: rule 3's `409`, with the paths.
    ///
    /// The sentence is fixed, and it describes **this** request's next step — the spec's own "merge the target
    /// into the session's branch and fix the conflicts; then retry", which is also what the Changes sheet's
    /// Resolve-with-agent affordance prompts. The paths are the payload.
    pub fn conflict(conflicts: Vec<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            body: ErrorBody {
                code: CONFLICT,
                message: Cow::Borrowed(
                    "the merge conflicts, so nothing was merged; merge the target into the session's \
                     branch and resolve the conflicts there, then merge again",
                ),
                conflicts: Some(conflicts),
            },
        }
    }

    /// What a publish whose body is not `{remote, branch?, confirm}` answers.
    ///
    /// The same code as [`Self::bad_body`] with this request's own fields, for the reason [`Self::bad_merge_body`]
    /// has the merge's. `branch` is named as optional because a publish without one pushes `agent/<id>` under its
    /// own name, which is item 12's ordinary request.
    pub fn bad_publish_body() -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            BAD_BODY,
            "the body must be a JSON object with a `remote` string, `confirm: true`, and optionally a `branch` \
             string",
        )
    }

    /// What a publish on a machine whose `publish.remotes` names no remote answers (item 12).
    ///
    /// A `403` with a sentence naming the config key and the next step, because the operator's move is a config
    /// edit and a restart — not a different request. Answered **before** the session is read: an endpoint the
    /// config turned off answers for no id at all.
    pub fn publish_disabled() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            PUBLISH_DISABLED,
            "this machine's `publish.remotes` config key names no remote, so publishing is disabled; add a \
             remote's name to `publish.remotes` and restart the server",
        )
    }

    /// What a publish naming a remote this machine does not push to answers.
    ///
    /// The **message** is the caller's, like [`Self::bad_target`]'s: a name the config does not list and a listed
    /// name the project's repository has no remote for are one code and two next steps.
    pub fn bad_remote(message: &'static str) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, BAD_REMOTE, message)
    }

    /// What a publish naming a protected destination answers (item 12's three names).
    pub fn protected_branch(message: &'static str) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, PROTECTED_BRANCH, message)
    }

    /// What a publish naming this machine's merge target answers.
    pub fn target_not_pushable(message: &'static str) -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            TARGET_NOT_PUSHABLE,
            message,
        )
    }

    /// What a publish without `confirm: true` answers.
    pub fn confirm_required(message: &'static str) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, CONFIRM_REQUIRED, message)
    }

    /// What a push the remote refused answers.
    ///
    /// `409` rather than `422`: the request was well formed and this machine was willing; the **remote** is what
    /// said no, and the operator's next step (fetch and integrate) changes the branch rather than the body.
    pub fn push_rejected(message: &'static str) -> Self {
        Self::new(StatusCode::CONFLICT, PUSH_REJECTED, message)
    }

    /// What a create or a resume answers on a data root below `min_free_gb` (spec item 14).
    ///
    /// The sentence carries both numbers, which is the one place in this envelope where the message is not a
    /// literal: the boot's sentence about the same machine names the same two numbers and offers the boot's fix
    /// ("install coreutils", "there is no data root yet"), while an operator who tapped a button needs to know how
    /// much space to free and nothing about a startup check (ADR-0008, ADR-0068).
    ///
    /// It is **shared by both requests**, which is why it says "this machine starts nothing" rather than "no new
    /// session": a create would make another one and a resume would bring back an existing one, so anything
    /// naming a *new* session would be describing only half the callers.
    ///
    /// `507` rather than `503`: the machine is able to serve everything else, and the thing that is missing is
    /// storage — the status item 14 names.
    pub fn disk_floor(available_gb: u64, min_free_gb: u64, data_root: &std::path::Path) -> Self {
        Self {
            status: StatusCode::INSUFFICIENT_STORAGE,
            body: ErrorBody {
                code: DISK_FLOOR,
                message: Cow::Owned(format!(
                    "{} has {available_gb} GB free and min_free_gb is {min_free_gb}, so this machine starts \
                     nothing: free some space, or lower min_free_gb if this machine really has room for fewer \
                     sessions",
                    data_root.display()
                )),
                conflicts: None,
            },
        }
    }

    /// What a request at the cap answers when there is nothing to evict.
    ///
    /// The same code and one sentence for both requests, because since ADR-0154 both of them evict: a create and a
    /// resume each stop the least recently active idle session and take its slot, and a caller that got this refusal
    /// is owed the reason it could not — a `running` or `starting` session is live and not evictable, so the
    /// operator's next move is to wait for the turn rather than to tap again (ADR-0022, ADR-0024).
    pub fn cap_without_idle() -> Self {
        Self::new(
            StatusCode::CONFLICT,
            CAP_REACHED,
            "this machine already runs the maximum number of live sessions and none of them is \
             idle, so there is no session to stop",
        )
    }

    /// What a create that failed for an unplanned reason answers.
    ///
    /// The message is one fixed sentence: a rusqlite error can carry the database path, so it
    /// goes to the log rather than to a client (ADR-0012).
    ///
    /// That is the contract for a failure inside this **server's own store** — one where the detail is a row, a query
    /// or a file a client has no business reading. A handler whose failure carries a *store's* detail still answers
    /// this sentence.
    pub fn internal() -> Self {
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            INTERNAL,
            "the server could not complete the request",
        )
    }

    /// What a Retrospective trigger answers while a run is already in progress.
    pub fn retrospect_running() -> Self {
        Self::new(
            StatusCode::CONFLICT,
            RETROSPECT_RUNNING,
            "a Retrospective is already running; wait for it to finish before starting another",
        )
    }

    /// What a Retrospective trigger answers when a precondition is missing.
    ///
    /// The message is the caller's, for [`Self::no_worktree`]'s reason: each precondition names its own repair.
    pub fn retrospect_unavailable(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusCode::CONFLICT, RETROSPECT_UNAVAILABLE, message)
    }

    /// What a press answers while an updater container already exists.
    ///
    /// The message is the caller's: the broker's sentence names the fixed container already in progress.
    pub fn update_running(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusCode::CONFLICT, UPDATE_RUNNING, message)
    }

    /// What a press answers when the updater could not be launched.
    ///
    /// The message is the caller's: the broker's refusal carries its own repair.
    pub fn update_unavailable(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusCode::CONFLICT, UPDATE_UNAVAILABLE, message)
    }

    /// What an update repair answers when the report is idle, running, succeeded or corrupt.
    ///
    /// The sentence carries the status the report gave, because the operator's next step is to wait for
    /// the running update or accept that there is nothing to repair.
    pub fn update_not_failed(status: &str) -> Self {
        Self::new(
            StatusCode::CONFLICT,
            UPDATE_NOT_FAILED,
            format!(
                "the last update is `{status}`, not `failed` or `rolled_back`, so there is nothing to repair"
            ),
        )
    }

    /// What an update repair answers when the fixed `holosmith` project is absent.
    pub fn project_missing(project: &str, path: &std::path::Path) -> Self {
        Self::new(
            StatusCode::CONFLICT,
            PROJECT_MISSING,
            format!(
                "the project `{project}` is missing at {}: an update repair session starts in that project, so \
                 restore or create it first",
                path.display()
            ),
        )
    }

    /// What an update repair answers when the report's commit is not an object in the project repository.
    pub fn unknown_commit(commit: &str, repository: &std::path::Path) -> Self {
        Self::new(
            StatusCode::CONFLICT,
            UNKNOWN_COMMIT,
            format!(
                "the update report names commit `{commit}`, which is not a commit in {}: the repair session \
                 cannot start from a commit this repository does not have",
                repository.display()
            ),
        )
    }

    /// What an update repair whose body is not exactly `{}` answers.
    ///
    /// The same code as [`Self::bad_body`] with this request's own shape: the code is the API and the
    /// sentence is prose (ADR-0008).
    pub fn bad_repair_body() -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            BAD_BODY,
            "the body of an update repair request must be the empty JSON object `{}`",
        )
    }

    /// What a request for a report that is not a current report answers.
    pub fn unknown_report() -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            NOT_FOUND,
            "there is no retrospective report with that stamp",
        )
    }

    /// What a create or a resume answers while the machine drains for a restart.
    ///
    /// `503` because the machine is temporarily unable to do what the request asks and the operator is the one
    /// who decides when it can again — not a `409`, which would say the *session* is in the wrong state, and not a
    /// `5xx` from the `internal` family, which would say nothing can be done about it. The sentence names the
    /// drain and the wait it is running, because those are the two things the operator needs to know: what is
    /// happening, and where to read when it is over.
    pub fn draining() -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            DRAINING,
            "this machine is draining for a restart, so it starts no new session and no new turn until the \
             drain finishes; `holosmith drain --wait` says when it has",
        )
    }

    /// What a request is refused with when the session's state does not accept it (, D2;
    /// ).
    ///
    /// One code per state, the state's own machine word: the spec names `session_stopped` (item 8)
    /// and `session_running` (item 12), adds `session_idle` (an abort with no turn to abort)
    /// and names it too (a steer with no turn). The family is the rule rather than a list of the codes the spec
    /// happens to spell, so `idle` is a member like the rest and there is no umbrella code.
    ///
    /// The **message** is the caller's, because it has to describe its own request: a resume's refusal must not read
    /// like a create's (the demo caught one route reusing another's sentence). Every caller passes a fixed sentence,
    /// which is why the envelope can keep its borrowed `&'static str`.
    pub fn not_in_state(status: crate::state::sessions::Status, message: &'static str) -> Self {
        use crate::state::sessions::Status;
        let code = match status {
            Status::Starting => SESSION_STARTING,
            Status::Idle => SESSION_IDLE,
            Status::Running => SESSION_RUNNING,
            Status::Stopped => SESSION_STOPPED,
            Status::Error => SESSION_ERROR,
            Status::Deleting => SESSION_DELETING,
        };
        Self::new(StatusCode::CONFLICT, code, message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(self.body)).into_response()
    }
}

/// The 500 every handler answers for a failure no client can fix: the operation and the error go
/// to the log, because a rusqlite message can carry the database path, and the client gets the one
/// fixed sentence. A machine failure whose own sentence is the repair is the exception and does not come
/// through here: [`ApiError::internal`]'s doc says which and why.
pub fn internal(operation: &'static str, error: impl Display) -> ApiError {
    tracing::error!(
        target: "holosmith::http",
        operation,
        %error,
        "a request could not be completed"
    );
    ApiError::internal()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_session_is_the_same_code_with_its_own_sentence() {
        // One code (the spec's), two sentences: an unknown *path* is not an unknown *session*, and a
        // client after a delete reads the second one.
        let error = ApiError::unknown_session();
        assert_eq!(error.status, StatusCode::NOT_FOUND);
        assert_eq!(error.body.code, NOT_FOUND);
        assert_ne!(error.body.message, ApiError::not_found().body.message);
        assert!(
            error.body.message.contains("session"),
            "the sentence does not describe the request: {}",
            error.body.message
        );
    }

    #[test]
    fn the_envelope_is_two_keys_in_order() {
        assert_eq!(
            serde_json::to_string(&ApiError::not_found().body)
                .expect("two string fields always serialise"),
            r#"{"code":"not_found","message":"no such endpoint"}"#
        );
    }

    #[test]
    fn not_found_is_a_404_with_the_specs_code() {
        let error = ApiError::not_found();
        assert_eq!(error.status, StatusCode::NOT_FOUND);
        assert_eq!(error.body.code, NOT_FOUND);
    }

    #[test]
    fn the_response_is_json() {
        let response = ApiError::not_found().into_response();
        assert_eq!(
            response
                .headers()
                .get(axum::http::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("application/json")
        );
    }

    fn assert_refusal(error: ApiError, code: &'static str) {
        assert_eq!(error.status, StatusCode::FORBIDDEN);
        assert_eq!(error.body.code, code);
        assert_eq!(
            error
                .into_response()
                .headers()
                .get(axum::http::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("application/json")
        );
    }

    #[test]
    fn bad_host_is_a_403_with_its_code() {
        assert_refusal(ApiError::bad_host(), BAD_HOST);
    }

    #[test]
    fn bad_origin_is_a_403_with_its_code() {
        assert_refusal(ApiError::bad_origin(), BAD_ORIGIN);
    }

    #[test]
    fn bad_client_is_a_403_with_its_code() {
        assert_refusal(ApiError::bad_client(), BAD_CLIENT);
    }

    #[test]
    fn bad_owner_is_a_403_with_its_code() {
        assert_refusal(ApiError::bad_owner(), BAD_OWNER);
    }

    fn assert_answer(error: ApiError, status: StatusCode, code: &'static str) {
        assert_eq!(error.status, status);
        assert_eq!(error.body.code, code);
        assert_eq!(
            error
                .into_response()
                .headers()
                .get(axum::http::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("application/json")
        );
    }

    #[test]
    fn bad_body_is_a_422_with_its_code() {
        assert_answer(
            ApiError::bad_body(),
            StatusCode::UNPROCESSABLE_ENTITY,
            BAD_BODY,
        );
    }

    #[test]
    fn unknown_field_is_a_422_with_its_code() {
        assert_answer(
            ApiError::unknown_field(),
            StatusCode::UNPROCESSABLE_ENTITY,
            UNKNOWN_FIELD,
        );
    }

    #[test]
    fn missing_idempotency_key_is_a_422_with_its_code() {
        assert_answer(
            ApiError::missing_idempotency_key(),
            StatusCode::UNPROCESSABLE_ENTITY,
            MISSING_IDEMPOTENCY_KEY,
        );
    }

    #[test]
    fn bad_idempotency_key_is_a_422_with_its_code() {
        assert_answer(
            ApiError::bad_idempotency_key(),
            StatusCode::UNPROCESSABLE_ENTITY,
            BAD_IDEMPOTENCY_KEY,
        );
    }

    #[test]
    fn bad_project_is_a_422_with_its_code() {
        assert_answer(
            ApiError::bad_project(),
            StatusCode::UNPROCESSABLE_ENTITY,
            BAD_PROJECT,
        );
        // The sentence is what the sheet draws under the field, so every name it refuses is a name it states: `.worktrees`
        // passes the alphabet and the two dot segments, and a refusal it did not explain would be a field nobody could
        // fix by reading it.
        assert!(
            ApiError::bad_project().body.message.contains(".worktrees"),
            "{}",
            ApiError::bad_project().body.message
        );
    }

    #[test]
    fn project_file_is_a_422_with_the_files_own_sentence() {
        // The sentence is the file's, so the two assertions that matter are the pair (422, its own code) and that the
        // sentence is not the code again: the page prints the sentence alone, and a code in front of a position would
        // push the position off a phone's line.
        let sentence = "projects/app/holosmith.toml:2:1: recipe: unknown key\n1 problem in \
                        projects/app/holosmith.toml"
            .to_string();
        let error = ApiError::project_file(sentence.clone());
        assert_eq!(error.body.message, sentence);
        assert_ne!(error.body.code, UNUSABLE_IMAGE);
        assert_answer(error, StatusCode::UNPROCESSABLE_ENTITY, PROJECT_FILE);
    }

    #[test]
    fn project_exists_is_a_409_naming_the_path_it_found() {
        let path = std::path::Path::new("/srv/projects/app");
        let error = ApiError::project_exists("app", path);
        assert_eq!(error.status, StatusCode::CONFLICT);
        assert_eq!(error.body.code, PROJECT_EXISTS);
        assert!(
            error.body.message.contains("/srv/projects/app"),
            "the sentence does not name what is in the way: {}",
            error.body.message
        );
        // And it is not the request's shape: a name that is already a directory is a different answer from a name that
        // is not one path segment, and only one of the two is worth retrying with the same body.
        assert_ne!(error.body.code, ApiError::bad_project().body.code);
    }

    #[test]
    fn bad_model_is_a_422_with_its_code() {
        assert_answer(
            ApiError::bad_model(),
            StatusCode::UNPROCESSABLE_ENTITY,
            BAD_MODEL,
        );
    }

    #[test]
    fn an_unserved_provider_is_one_422_code_with_a_sentence_per_fact() {
        // The client's move is one — send a model string this machine can serve — while the operator's next step
        // is the sentence's: one names the command and the table, the other names the command with the provider it
        // has to carry. Neither carries a code or an internal reference, and neither is `bad_model`'s: the model
        // string is well formed. The code is true of both facts: the model names a provider this machine does not
        // serve.
        for error in [
            ApiError::unknown_model_provider("not-a-provider"),
            ApiError::provider_without_key("opencode-go"),
        ] {
            assert!(
                !error.body.message.contains(MODEL_PROVIDER_UNSERVED),
                "a message repeats its code: {}",
                error.body.message
            );
            assert!(
                error.body.message.contains("holosmith key set"),
                "the sentence does not name the next step: {}",
                error.body.message
            );
            assert_answer(
                error,
                StatusCode::UNPROCESSABLE_ENTITY,
                MODEL_PROVIDER_UNSERVED,
            );
        }
        assert_eq!(
            ApiError::provider_without_key("opencode-go").body.message,
            "the model names the provider \"opencode-go\" and this machine holds no key for it: run \
             `holosmith key set opencode-go`"
        );

        // The unknown-provider sentence leads with the command, not with the provider-free fallback: a bare id
        // is resolved across every provider that has a key, so pi answers several candidates with
        // `status: "ambiguous"`. The fallback stays, second, and the table follows the command that needs a name.
        let unknown = ApiError::unknown_model_provider("not-a-provider")
            .body
            .message;
        let command = unknown
            .find("`holosmith key set <provider>`")
            .unwrap_or_else(|| panic!("the sentence does not lead to the command: {unknown}"));
        let fallback = unknown
            .find("model id with no provider")
            .unwrap_or_else(|| panic!("the sentence drops the provider-free fallback: {unknown}"));
        assert!(command < fallback, "the fallback leads: {unknown}");
        assert!(
            unknown.contains(&crate::key::provider_ids().join(", ")),
            "the unknown-provider sentence does not name the table: {unknown}"
        );
    }

    #[test]
    fn every_project_refusal_is_a_422_with_its_own_code_and_its_own_sentence() {
        // The four refusals. A code each because the operator's next step differs per hole, and a sentence each
        // because the page prints the sentence alone: a shared sentence would make the codes indistinguishable to
        // the human even though the machine can tell them apart. The fourth is the recipe's, and its sentence is
        // built from the path the resolver found — here a stand-in, since what this test measures is the pair.
        let mut sentences = std::collections::BTreeSet::new();
        for (error, code) in [
            (ApiError::git_not_directory(), GIT_NOT_DIRECTORY),
            (ApiError::submodules_present(), SUBMODULES_PRESENT),
            (ApiError::worktree_config_enabled(), WORKTREE_CONFIG_ENABLED),
            (
                ApiError::unusable_image(
                    "/srv/projects/app/docker/Dockerfile is empty".to_string(),
                ),
                UNUSABLE_IMAGE,
            ),
        ] {
            assert!(
                !error.body.message.contains(code),
                "a message repeats its code: {}",
                error.body.message
            );
            sentences.insert(error.body.message.clone());
            assert_answer(error, StatusCode::UNPROCESSABLE_ENTITY, code);
        }
        assert_eq!(sentences.len(), 4, "two project refusals share a sentence");
    }

    #[test]
    fn a_project_refusal_is_not_the_code_a_bad_project_name_answers() {
        // `bad_project` is the request's shape and `git_not_directory` is the repository's: one is fixed
        // by correcting what the client sent, the other by fixing the checkout on the machine.
        assert_ne!(ApiError::bad_project().body.code, GIT_NOT_DIRECTORY);
        assert_ne!(
            ApiError::bad_project().body.message,
            ApiError::git_not_directory().body.message
        );
    }

    #[test]
    fn bad_thinking_is_a_422_with_its_code() {
        assert_answer(
            ApiError::bad_thinking(),
            StatusCode::UNPROCESSABLE_ENTITY,
            BAD_THINKING,
        );
    }

    #[test]
    fn cap_without_idle_is_a_409_with_its_code() {
        assert_answer(
            ApiError::cap_without_idle(),
            StatusCode::CONFLICT,
            CAP_REACHED,
        );
    }

    #[test]
    fn internal_is_a_500_with_its_code() {
        assert_answer(
            ApiError::internal(),
            StatusCode::INTERNAL_SERVER_ERROR,
            INTERNAL,
        );
    }

    #[test]
    fn update_repair_refusals_are_409_with_their_own_codes_and_sentences() {
        let not_failed = ApiError::update_not_failed("succeeded");
        assert!(
            not_failed.body.message.contains("succeeded"),
            "the sentence does not name the status: {}",
            not_failed.body.message
        );
        assert_answer(not_failed, StatusCode::CONFLICT, UPDATE_NOT_FAILED);
        assert_ne!(
            ApiError::update_not_failed("idle").body.message,
            ApiError::update_not_failed("succeeded").body.message,
            "two statuses share one sentence"
        );

        let path = std::path::Path::new("/srv/projects/holosmith");
        let missing = ApiError::project_missing("holosmith", path);
        assert!(
            missing.body.message.contains("holosmith")
                && missing.body.message.contains("/srv/projects/holosmith"),
            "the sentence does not name the project and path: {}",
            missing.body.message
        );
        assert_answer(missing, StatusCode::CONFLICT, PROJECT_MISSING);

        let commit = "0123456789abcdef0123456789abcdef01234567";
        let unknown = ApiError::unknown_commit(commit, path);
        assert!(
            unknown.body.message.contains(commit)
                && unknown.body.message.contains("/srv/projects/holosmith"),
            "the sentence does not name the commit and repository: {}",
            unknown.body.message
        );
        assert_answer(unknown, StatusCode::CONFLICT, UNKNOWN_COMMIT);
    }

    #[test]
    fn bad_repair_body_is_422_bad_body_with_a_repair_specific_sentence() {
        let error = ApiError::bad_repair_body();
        assert_ne!(error.body.message, ApiError::bad_body().body.message);
        assert!(
            error.body.message.contains("{}"),
            "the sentence does not name the body's shape: {}",
            error.body.message
        );
        assert_answer(error, StatusCode::UNPROCESSABLE_ENTITY, BAD_BODY);
    }

    #[test]
    fn a_request_a_state_refuses_is_a_409_naming_that_state() {
        // One code per state, and the code is the state's own machine word: `Status::as_str` is
        // where the word lives, so the constants are proved against it rather than restated.
        use crate::state::sessions::Status;
        for status in Status::ALL {
            let error = ApiError::not_in_state(status, "the session is not running");
            assert_eq!(error.status, StatusCode::CONFLICT, "{status}");
            assert_eq!(
                error.body.code,
                format!("session_{}", status.as_str()),
                "{status}"
            );
            assert_eq!(error.body.message, "the session is not running", "{status}");
            assert_eq!(
                error
                    .into_response()
                    .headers()
                    .get(axum::http::header::CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok()),
                Some("application/json"),
                "{status}"
            );
        }
        assert_eq!(SESSION_STARTING, "session_starting");
        assert_eq!(SESSION_IDLE, "session_idle");
        assert_eq!(SESSION_RUNNING, "session_running");
        assert_eq!(SESSION_STOPPED, "session_stopped");
        assert_eq!(SESSION_ERROR, "session_error");
        assert_eq!(SESSION_DELETING, "session_deleting");
    }
}
