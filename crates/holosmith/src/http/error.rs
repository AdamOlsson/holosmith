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
/// (A forced host removal spends `?force=true`, and that one is read leniently — its absence is legal and a typo
/// fails safe — but the hosts route reads it with `hosts::force_requested` rather than through this code.)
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

/// A forwarded call named a machine this registry does not hold (ADR-0074).
///
/// `404` because the path named nothing this machine knows, and the client's next step is to read the registry:
/// the four "wrong name" refusals of this API are one status and four sentences.
pub const UNKNOWN_HOST: &str = "unknown_host";

/// A path a hub was asked to relay and will not.
///
/// One sentence today — the host registry is each machine's own, so `/api/hosts/…` is not a path a hub relays — and
/// the code exists so a client can tell "this proxy will not" from "that machine does not have it".
pub const NOT_FORWARDED: &str = "not_forwarded";

/// The peer did not answer a forwarded call inside the forwarding timeout (ADR-0074).
pub const UPSTREAM_TIMEOUT: &str = "upstream_timeout";

/// A forwarded call could not reach the machine it was addressed to (ADR-0074).
pub const UPSTREAM_UNREACHABLE: &str = "upstream_unreachable";

/// A create on a machine whose role runs no sessions (spec's `Roles`).
pub const SESSIONS_DISABLED: &str = "sessions_disabled";

/// The caller is a machine that is not a hub this one accepts forwarded calls from (spec item 4, V11).
///
/// `403`: the route exists, the *machine* will not be driven by this caller, and no retry changes that — the fix is
/// on the caller (it is not the listed hub) or on this machine's `allowed_hubs`, which no answer may describe.
pub const PEER_NOT_ALLOWED: &str = "peer_not_allowed";

/// The caller's tailnet identity could not be read, so this machine cannot tell a hub from anything else.
///
/// A second code rather than one, because the two facts need different fixes: one is "this machine is not your
/// hub", the other is "this machine's daemon did not answer" — and `doctor`'s Tailscale finding is where the
/// second one is diagnosed.
pub const PEER_UNVERIFIABLE: &str = "peer_unverifiable";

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

/// The machine is draining for a restart, so it starts no new session and no new turn (, spec item 10
/// step 3).
///
/// The family's first non-4xx code, and deliberately not a `409`: a state refusal says "this session cannot take
/// that request", while this one says "this *machine* cannot take it right now, and the operator is the reason".
pub const DRAINING: &str = "draining";

/// A promotion is already running on this machine (ADR-0110 D4).
///
/// One at a time is the transient unit's own rule — systemd refuses a second unit under a live name — so this code is
/// a measurement of that refusal and not a flag in `serve` that the restart the job performs would reset.
///
/// The message is the caller's: it names the unit and the log, which is the whole of what a client can do about it.
pub const UPDATE_RUNNING: &str = "update_running";

/// A promotion was asked of a machine with no release tree.
///
/// `409` and not `404`: the route exists and the machine could take the request on any other day — what is missing is
/// the tree a promotion switches and the unit it restarts, which is one `scripts/deploy.sh` away.
pub const NOT_DEPLOYED: &str = "not_deployed";

/// A promotion request's `commit` is not `master`'s any more (ADR-0110 D3).
///
/// The token is **optimistic concurrency, not a vouch**: the page rendered this commit and the request carried it
/// back, so a press that arrives after `master` moved is a press about a tree nobody looked at.
pub const STALE_CANDIDATE: &str = "stale_candidate";

/// This machine has no candidate to promote.
///
/// One code for the five facts `candidate::Refusal` tells apart — no `[update] source`, not a repository, `HEAD` on
/// another branch, a `master` with no commit, a dirty tree — because the client's move is one (read the sentence) and
/// each sentence names the single command that repairs it.
pub const NO_CANDIDATE: &str = "no_candidate";

/// This machine will not start a promotion at all: the config's `[update] enabled` is false, or its role is `hub`.
///
/// Two facts share it — a config key, and the role's choice of machine: the client's move is one (stop offering the
/// button), while which of the two is the reason is the sentence's.
pub const UPDATE_DISABLED: &str = "update_disabled";

/// A promotion was asked of a machine whose systemd is older than the floor a promotion's job needs.
///
/// `409` and not `403`, for [`NOT_DEPLOYED`]'s reason: the route exists, this machine may promote, and the client
/// could press on another machine or after the operator's distribution upgraded — what refuses is a version, which
/// is the machine's fact and not the request's. One code for the one thing to change, and the message names it.
pub const SYSTEMD_TOO_OLD: &str = "systemd_too_old";

/// A promotion's candidate carries a lock the image the gate would run in never vendored (ADR-0187).
///
/// `409` for [`SYSTEMD_TOO_OLD`]'s reason rather than the `422` [`STALE_CANDIDATE`] carries: the request is the page's
/// own — that commit is `master`'s — and what refuses is the pair (this candidate's lock, the image this machine has),
/// which a host act changes: fetch the lock, rebuild this project's image from it, and the same press answers. The
/// message is the check's, which names that act (ADR-0127).
///
/// This is the one refusal in the family that is a **measurement**, and it is measured through the candidate tree's own
/// `scripts/deploy.sh --check` rather than by anything in this binary (ADR-0187): the route asks the script the gate's
/// own first precondition, and a check that could not be made refuses nothing.
pub const STALE_CRATE_SET: &str = "stale_crate_set";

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

/// A host registration's `name` is not one a registry row may have (spec item 4).
///
/// Its own code rather than a sentence on [`BAD_HOST_URL`], because the two are two fields: a client that showed
/// "that URL is wrong" for an uppercase name would be describing the wrong input. The name is also the one field
/// [`LOCAL`](crate::hosts::LOCAL) reserves, so the sentence says which rule it broke.
pub const BAD_HOST_NAME: &str = "bad_host_name";

/// A host registration's `url` is not one this machine will register (spec item 4).
///
/// One code for the four facts item 4 spells — the scheme is not http(s), the host is neither a MagicDNS name nor an
/// address in 100.64.0.0/10, the port is outside the allowed range, the value is not an origin at all — for
/// [`CAP_REACHED`]'s reason one family over: the client's move is one (send a URL this machine will forward to)
/// while the operator's next step is the sentence's.
pub const BAD_HOST_URL: &str = "bad_host_url";

/// A host answered, and what it answered is not a Holosmith health reply (spec item 4).
///
/// Item 4's "the `/api/health` reply must carry the Holosmith name and version fields; anything else is rejected
/// with a distinct code", which is this code and not [`BAD_BODY`]: the body was the client's, this answer was the
/// **other machine's**. It is also not "unreachable" — nothing answered is a row marked unreachable, while this is a
/// machine that answered and is not one of ours, so the registration is refused rather than stored.
pub const NOT_HOLOSMITH: &str = "not_holosmith";

/// A host could not be removed because the machine it names is running sessions (spec item 4).
///
/// The `409` item 4's last bullet asks for, and the same shape as [`CAP_REACHED`]: the request was well formed and
/// this machine can take it, but something live is in the way, and `?force=true` is how an operator says they meant it.
pub const HOST_BUSY: &str = "host_busy";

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
    /// The sentence is the recipe's own ([`crate::projectimage::Unusable::sentence`]): it names the path, what is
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

    /// What a promotion request answers while another one is running (ADR-0110 D4).
    ///
    /// The message is the caller's, like [`Self::host_busy`]'s: it carries the unit systemd holds and the file the
    /// job's output is being written to, which are the two facts a client shows and an operator reads.
    pub fn update_running(unit: &str, log: &std::path::Path) -> Self {
        Self::new(
            StatusCode::CONFLICT,
            UPDATE_RUNNING,
            format!(
                "a promotion is already running on this machine: `{unit}` is the unit systemd is holding, and its \
                 output is being written to {}. One runs at a time, so this request started nothing — wait for that \
                 unit to end and read the log meanwhile",
                log.display()
            ),
        )
    }

    /// What a promotion request answers on a machine with no release tree.
    ///
    /// The **message** is the caller's because it names the path that is missing, which is the machine's own layout
    /// rather than a constant; the repair it ends with is the deploy that writes it.
    pub fn not_deployed(releases: &std::path::Path) -> Self {
        Self::new(
            StatusCode::CONFLICT,
            NOT_DEPLOYED,
            format!(
                "this machine has no release tree: {} is not there, so there is no `current` for a promotion to \
                 switch and no release the unit runs. Install this machine with `scripts/deploy.sh` first, and then
                 press promote again",
                releases.display()
            ),
        )
    }

    /// What a promotion request carrying a commit that is not `master`'s answers.
    ///
    /// The message is [`crate::candidate::Stale`]'s own sentence, which names both commits and the next step: the
    /// comparison is one function for the page and the request, so the refusal cannot word it twice.
    pub fn stale_candidate(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, STALE_CANDIDATE, message)
    }

    /// What a promotion request answers on a machine whose systemd is below [`crate::update::FLOOR`].
    ///
    /// The message is [`crate::update::below_floor`]'s own sentence, which names the version that machine reports, the
    /// floor, and the distribution's systemd as the only move: the route, both verbs and a pass all refuse with it, so
    /// one version cannot be spelled four ways.
    pub fn systemd_too_old(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusCode::CONFLICT, SYSTEMD_TOO_OLD, message)
    }

    /// What a promotion request answers when the candidate's locks are not the ones this machine's image vendored.
    ///
    /// The message is the candidate tree's own `scripts/deploy.sh --check`'s sentence, which names the host act: a
    /// second wording here would be a second answer to one question, and the script is where the repair is spelled
    /// (ADR-0187). A check that could not be made is not this refusal — [`crate::http::update`]'s route lets that press
    /// through (ADR-0044).
    pub fn stale_crate_set(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusCode::CONFLICT, STALE_CRATE_SET, message)
    }

    /// What a promotion request answers on a machine with no candidate.
    ///
    /// The message is [`crate::candidate::Refusal`]'s sentence, which names the one command that repairs each of the
    /// five shapes: an operator reading a page has to be able to act on it, and a second wording here would be a
    /// second answer to one question.
    pub fn no_candidate(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusCode::NOT_FOUND, NO_CANDIDATE, message)
    }

    /// What a promotion request answers on a machine whose `[update] enabled` is `false`.
    ///
    /// A `403` for [`Self::publish_disabled`]'s reason: the route exists, the *machine* will not do it, and no retry on
    /// this machine changes that — the operator's move is a config edit and a restart. The key is a **kill switch**
    /// (ADR-0112): `true` is the default, so a machine that answers this is one whose own file turned the route off,
    /// which is why the sentence offers removing the line beside setting it.
    pub fn update_disabled() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            UPDATE_DISABLED,
            "this machine's `[update] enabled` config key is false, so no promotion may be started from a request \
             here; remove that line or set it to `true` in the config file, with `[update] source` naming the checkout \
             a promotion would build, and restart the server",
        )
    }

    /// What a promotion request answers on a `hub`.
    ///
    /// The same code with the role's own sentence, for the reason [`Self::cap_without_idle`] has one: the client's
    /// move is one (press it elsewhere) while the machine's reason is the sentence's. A `hub`
    /// promotes nothing for itself — no release tree, no Docker for the gate's container — and the next step is a
    /// server, reached through this machine's forward route.
    pub fn hub_cannot_promote() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            UPDATE_DISABLED,
            "this machine's role is `hub`, so it starts no promotion of its own: a hub has no release tree and no \
             Docker to run the gate in. Press promote on a server, through this machine's \
             /api/hosts/<name>/update",
        )
    }

    /// What `GET /api/update` answers before this machine has run a promotion.
    ///
    /// The [`Self::unknown_session`] shape, and the code is that constructor's `not_found` rather than a
    /// `no_promotion` of its own: one code for "the route is there and what it names is not", which is why a client
    /// switches on `not_found` here and reads the sentence to know what was missing. The sentence is about the report
    /// file rather than about the endpoint — a `404` reading "no such endpoint" would be a lie about the table, and a
    /// `200` with nothing in it would leave a client with no state to render. **`no_promotion` is this module's name for
    /// the answer, not a word on the wire**: a page that switched on it would never match.
    pub fn no_promotion() -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            NOT_FOUND,
            "no promotion has run on this machine yet: this endpoint answers the last one, read from the report its \
             job writes",
        )
    }

    /// What a promotion request answers when the transient unit could not be started at all.
    ///
    /// `500` and not a refusal: the request was well formed, this machine may promote, and the manager or the launcher
    /// is what failed. The message is [`crate::update::start`]'s own sentence, which names the child that refused and
    /// what its absence means — a machine with no `systemd-run` cannot promote today — because that sentence is the
    /// repair, and a fixed 500 would hide it.
    pub fn update_not_started(said: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, INTERNAL, said)
    }

    /// What a promotion request whose body is not `{commit}` answers.
    ///
    /// The same code as [`Self::bad_body`] with this request's own field: the code is the API and the sentence is
    /// prose (ADR-0008), so a client told about a create's four fields would be describing the wrong request.
    pub fn bad_update_body() -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            BAD_BODY,
            "the body must be a JSON object with a `commit` string: the commit the page was rendered from, which \
             this machine compares with `master`'s before it starts anything",
        )
    }

    /// What a registration whose body is not `{name, url}` answers.
    ///
    /// The same code as [`Self::bad_body`] with this request's own fields: the code is the API and the sentence is
    /// prose (ADR-0008), so a client told about a create's fields would be describing the wrong request.
    pub fn bad_host_body() -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            BAD_BODY,
            "the body must be a JSON object with a `name` and a `url` string",
        )
    }

    /// What a forwarded call naming a machine this registry does not hold answers.
    ///
    /// The message names the registry rather than the path: the caller is a client of *this* machine, and the row it
    /// probably meant is one `GET /api/hosts` shows.
    pub fn unknown_host(name: impl Into<Cow<'static, str>>) -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            UNKNOWN_HOST,
            format!(
                "no host in this machine's registry is called {}",
                name.into()
            ),
        )
    }

    /// What a path a hub will not relay answers.
    pub fn not_forwarded(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusCode::FORBIDDEN, NOT_FORWARDED, message)
    }

    /// What a forwarded call whose peer did not answer in time answers.
    ///
    /// `504`, and the message carries the machine and the bound: the client can neither fix nor retry it on this
    /// machine, and the sentence says which machine was asked and for how long.
    pub fn upstream_timeout(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusCode::GATEWAY_TIMEOUT, UPSTREAM_TIMEOUT, message)
    }

    /// What a forwarded call whose peer could not be reached answers.
    pub fn upstream_unreachable(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusCode::BAD_GATEWAY, UPSTREAM_UNREACHABLE, message)
    }

    /// What a create on a hub answers (the spec's `Roles`: a hub runs no sessions).
    ///
    /// `403` for `publish_disabled`'s reason: the route exists, the *machine* will not do it, and no retry on this
    /// machine changes that — the operator creates the session on a server, which this machine forwards to.
    pub fn sessions_disabled() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            SESSIONS_DISABLED,
            "this machine's role is `hub`, so it has no Docker and starts no sessions: create one on a server, \
             through this machine's /api/hosts/<name>/sessions",
        )
    }

    /// What a forwarded request whose body is too large answers.
    ///
    /// The create's code with **this** route's sentence: a body over the bound is the same fact wherever it arrives,
    /// and a client told about the create's four fields would be describing the wrong request.
    pub fn bad_forward_body() -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            BAD_BODY,
            "a forwarded request's body must be at most 2 MiB: this machine relays it whole, so a larger one is \
             refused here rather than buffered",
        )
    }

    /// What a call from a machine that is not a listed hub answers (spec item 4, V11).
    ///
    /// The message is the trust check's own sentence: it names the peer's address and the node the tailnet named for
    /// it, and never this machine's list (`crate::trust::Refusal`).
    pub fn peer_not_allowed(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusCode::FORBIDDEN, PEER_NOT_ALLOWED, message)
    }

    /// What a call whose tailnet identity could not be read answers.
    pub fn peer_unverifiable(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusCode::FORBIDDEN, PEER_UNVERIFIABLE, message)
    }

    /// What a registration whose `name` is not one a registry row may have answers.
    ///
    /// The **message** is the caller's, like [`Self::bad_target`]'s: an uppercase name, a name too long for a path
    /// segment and `local` are one code and three sentences.
    pub fn bad_host_name(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, BAD_HOST_NAME, message)
    }

    /// What a registration whose `url` this machine will not register answers.
    ///
    /// The message is the caller's for [`Self::bad_host_name`]'s reason: item 4's four facts are one code and four
    /// sentences, and each names the rule it broke.
    pub fn bad_host_url(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, BAD_HOST_URL, message)
    }

    /// What a registration of a machine that answered something other than a health payload answers.
    ///
    /// `422` rather than `503`: nothing on this machine is unavailable — the *host* is not one of ours, and the
    /// client's next step is to fix the URL rather than to retry.
    pub fn not_holosmith(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, NOT_HOLOSMITH, message)
    }

    /// What a removal of a host with live sessions answers unless it is forced.
    ///
    /// The message carries the count, because "one session" and "three" are the same next step and different
    /// sentences an operator reads before forcing.
    pub fn host_busy(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusCode::CONFLICT, HOST_BUSY, message)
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
    /// or a file a client has no business reading. [`Self::update_not_started`] is the one `500` that does not keep it,
    /// and deliberately: what failed there is the machine's own program refusing (`systemd-run`, or the binary a unit
    /// would run), and that program's sentence names the child and the repair, which is the whole of what the operator
    /// can act on. The paths in it are the machine's layout rather than anything private — `not_deployed` names the
    /// release tree to the same caller for the same reason — and the caller is on this machine's tailnet, which is the
    /// authority that may already press this route. A handler whose failure carries a *store's* detail still answers
    /// this sentence.
    pub fn internal() -> Self {
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            INTERNAL,
            "the server could not complete the request",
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
    pub fn not_in_state(status: crate::sessions::Status, message: &'static str) -> Self {
        use crate::sessions::Status;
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

/// A machine-to-machine refusal, as the control listener's answer.
///
/// The mapping lives here rather than in [`crate::trust`] for ADR-0008's reason: the codes are this module's, and a
/// refusal that carried its own status and JSON would be a second envelope. The decision is the trust check's and
/// the spelling is this module's — one decision, one spelling — and it names no `allowed_hubs` entry
/// (`crate::trust::Refusal`'s doc says why).
impl From<&crate::trust::Refusal> for ApiError {
    fn from(refusal: &crate::trust::Refusal) -> Self {
        Self::new(
            StatusCode::from_u16(refusal.status()).unwrap_or(StatusCode::FORBIDDEN),
            refusal.code(),
            refusal.sentence(),
        )
    }
}

/// The 500 every handler answers for a failure no client can fix: the operation and the error go
/// to the log, because a rusqlite message can carry the database path, and the client gets the one
/// fixed sentence. A machine failure whose own sentence is the repair is the exception and does not come
/// through here: [`ApiError::update_not_started`] and [`ApiError::internal`]'s doc say which and why.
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
    fn a_request_a_state_refuses_is_a_409_naming_that_state() {
        // One code per state, and the code is the state's own machine word: `Status::as_str` is
        // where the word lives, so the constants are proved against it rather than restated.
        use crate::sessions::Status;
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
