//! `POST /api/update`, `GET /api/update` and `GET /api/update/candidate`: a promotion started from a request, the
//! last one read back, and the commit a press would make live (ADR-0110).
//!
//! The app's update screen needs three things the route table did not have: a way to **start** a job, a way to see
//! how it is going **after the process that served the request has been replaced** — which a promotion does on
//! purpose, because its last step restarts the unit it runs under — and a way to name the commit a press would make
//! live **before** there is one. So the three routes are one set:
//!
//! - `start` refuses what it can refuse, starts [`crate::update::start`]'s transient unit, and answers
//!   `202 {job, since}`. It writes no file: the job owns its report, and a route that seeded one could claim a run it
//!   did not start.
//!
//! # The job is the deploy script, and the route names no verb
//!
//! The transient unit runs the **candidate tree's own** `scripts/deploy.sh --with-gate`, so a promotion is one command
//! a machine can also be handed by hand and the script is the whole lifecycle rather than a caller of it. The route's
//! argv is then four facts and no verb: the script, `--with-gate` (the phase a press exists for — ADR-0110 D2's gate as
//! the acknowledgement), the report path this module answers from, the install tree and config `serve` itself was
//! given, and the commit the press carried. Nothing here composes a command line the script does not take, and the
//! word `update` is not in it at all.
//! - `last` answers the **report file and the log** and nothing else, which is why it keeps answering across the
//!   restart: both are under the data root, and neither is in this process's memory.
//! - `candidate` answers the checkout a press would build — `{source, commit, tag}` — or the refusal a press would
//!   get, so the page can draw the commit it is offering and send that same commit back.
//!
//! # Why the candidate is a route of its own
//!
//! Because `last` is **polled while a job runs** — every few seconds, for the three quarters of an hour a gate takes
//! — and the candidate is [`candidate::resolve`]'s five `git` children. A field on `last` would make every poll five
//! processes, and it would answer a question the report's file cannot hold: a report's own `candidate` is the commit
//! a run was **about**, not the commit a press would make live now. Those are the two ends of the staleness token
//! [`candidate::Candidate::stale`] compares, and a page that rendered the report's would send a commit `master` may
//! have left behind. So the report gains nothing, `last` keeps its shape, and a page reads the candidate once and the
//! job as often as it likes.
//!
//! # The POST's refusals, in the order they are asked
//!
//! 1. **the body** — `{commit}` and no other field, `422 bad_body` / `422 unknown_field` (the create's split);
//! 2. **the role** — a `hub` answers `403 update_disabled` with the role's own sentence. The route is **not** hidden
//!    behind the role the way the forward route is: a page asking a hub "may I promote?" has to be answered, and
//!    "there is no such endpoint" would leave it drawing a button against a `404`;
//! 3. **the switch** — `[update] enabled` is `true` by default (ADR-0112), and a machine whose file writes `false`
//!    answers `403 update_disabled`: a kill switch for the operator who wants a machine nobody may restart from a
//!    browser, rather than the opt-in it used to be;
//! 4. **the release tree** — a machine that never deployed has nothing to switch and no release the unit runs:
//!    `409 not_deployed`;
//! 5. **the systemd floor** — the version a promotion's job needs ([`update::FLOOR`], 240), asked with one
//!    `systemctl --version` child: `409 systemd_too_old` with the version this machine reports. It is after the release
//!    tree and **before** the candidate's five `git` children, because a machine under the floor cannot promote any
//!    tree, and a version that could not be measured refuses nothing ([`update::below_floor`]);
//! 6. **the candidate** — [`crate::candidate::resolve`]'s five `git` reads, off the request's task: no candidate at
//!    all is `404 no_candidate`, one sentence per shape, each naming the command that repairs it;
//! 7. **the token** — the request's `commit` against `master`'s now: `422 stale_candidate` naming both commits;
//! 8. **the crate set** — the gate's own first precondition, asked of the candidate tree's own
//!    `scripts/deploy.sh --check` in one child: `409 stale_crate_set` carrying that script's sentence when it answered
//!    `3`, because a candidate whose lock the image the gate would run in never vendored cannot be verified on this
//!    machine and the repair is a host act (ADR-0186). **Only `3` refuses**: `0`, `1`, `2`, `125`, `127`, a tree whose
//!    script predates `--check` and a machine with no daemon are a question that could not be put, and a press is not
//!    refused on a fact nobody has (ADR-0044).
//!
//! `GET /api/update/candidate` asks 2, 3 and 6, in that order and with those answers, because a page told "here is
//! what a press would do" by a machine that would refuse the press would be drawing a button for a `403`.
//! [`promotable`] is the one spelling of 2 and 3 and [`resolve_candidate`] of 6, so the two routes cannot drift.
//!
//! Then, and only then, the unit starts. **No digest is echoed and no acknowledgement is taken**: the gate is the
//! acknowledgement (ADR-0110 D2), so a request carrying a digest would be a client vouching for bytes this machine
//! has not built yet, and the commit it does carry is an optimistic-concurrency token rather than a vouch.
//!
//! # What the GET answers, and where "running" comes from
//!
//! The report file is `scripts/deploy.sh`'s own shape, written by the script behind
//! `--report <data>/update.json`, and the `GET` relays that object — through the file's bytes, not through a second
//! type — and adds the one fact the report does not hold: the log's last lines. A route that re-typed the report would
//! be a second spelling of one
//! run, and a report written by an older release's job would stop being readable at exactly the moment an operator is
//! reading it to find out what happened. The relay has one gap, and it lasts one promotion after an upgrade: `since`
//! is this release's field, so a report the **previous** release's job wrote carries none, and that `GET` answers a run
//! with no date until a job of this release writes the file again. A client renders such a run's start as unknown;
//! parsing the object into a type that could default the field would be the second spelling this paragraph refuses.
//!
//! **`running` is the job's own first write.** `scripts/deploy.sh` writes the seed before its first phase, so "a
//! promotion is under way, and it began at `since`" is a question this file answers as soon as a job of this release
//! has started. **Before that it does not, and the window is not milliseconds**: [`update::start`]'s `systemd-run`
//! returns when the unit is *queued* rather than when its pass begins, and the job then loads its config and resolves
//! its candidate — so between the `202` and the seed the `GET` answers the **previous** promotion's ending, or
//! [`ApiError::no_promotion`]'s `404` when this machine has never promoted. The client's rule closes it with the two
//! clocks this header distinguishes: a report whose `since` is **before** the `202`'s is not this run yet, so the page
//! keeps waiting rather than rendering the last run as this one.
//!
//! The cost beyond that window is named rather than hidden: a job that is killed leaves `running` in place, and it says
//! so until the next run writes its own seed. The alternative — asking `systemctl --user is-active` on a `GET` — would
//! be a child per poll and a second source of truth for a fact the file already holds, and a route-written seed would
//! be a claim about a start this process never saw complete.
//!
//! **`since` is written twice and means one thing.** The `202` carries the instant this machine accepted the start
//! (the route's clock, before the unit was asked for); the report carries the instant the job's own pass began, which
//! is later by however long the unit took to be queued and to start — the window above, and the reason the two values
//! are compared rather than assumed equal. A client renders the report's, from the `GET`; a caller that has not polled
//! yet has the `202`'s.
//!
//! # The one layer, and no rule of its own
//!
//! All three routes sit in [`crate::http::router`]'s one table, so ADR-0010's four header checks and the trust check
//! apply to them because `App::new` wraps the whole table and for no other reason — no hand-written guard, and no
//! entry in `is_guard_exempt`. The `POST` adds **no rule the merge route does not already have** (ADR-0110 D1): no
//! login header, no owner check beyond the configured one, no promoter credential. The authority is the tailnet.
//!
//! # What this module does not decide
//!
//! **The gate, the space it needs and the promotion.** `scripts/deploy.sh` runs the gate — `--with-gate`'s phase,
//! after its own `df` — and promotes the artifact that gate left; this module starts that command and reads what it
//! wrote. **The page's sentences** are the app's (`web/src/service.ts`): what a disabled button says and how a job's
//! lines are drawn are the browser's to decide, and nothing here spells a sentence a page shows.
//!
//! **The crate set, which the route asks and does not read.** Refusal 8 is the gate's own first precondition put to the
//! candidate tree's script, so what composes the image tag, asks the daemon for it and runs the check in it is that
//! tree's own code: nothing here reads a lock or consults a marker's path (ADR-0127 D3, ADR-0186). That is one
//! child and not the gate — a `bash`, a `sha256sum` and one `docker image inspect`, and a `docker run` only where the
//! image is already there — which is what makes it affordable on a press. **The gate's exit-3 path is unchanged**: a
//! candidate that meets a stale set anyway — a script older than `--check`, a set that went stale between the two reads
//! — still ends its run as `stale crate set` with the host act's sentence.
//!
//! **The page's knowledge of the floor and of the crate set.** `GET /api/update/candidate` asks 2, 3 and 6 and not the
//! floor, so a page on a machine whose systemd is below [`update::FLOOR`] still draws a button for a press; the press is
//! what answers, with a `409 systemd_too_old` whose sentence is the version. The crate set is not asked there either,
//! one layer down: it is a `docker image inspect` and, when the image is there, a `docker run`, per page load — and the
//! answer belongs to the press, which is the one place a caller can act on it. Adding either question to that `GET`
//! would make every page load pay for a fact the press already answers, and the page renders an unknown code as
//! `code: sentence`, which is enough for a machine that cannot promote at all until its distribution upgrades or its
//! image is rebuilt.

use std::ffi::OsString;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde_json::{Value, json};

use crate::candidate;
use crate::clock;
use crate::config::{Config, Role};
use crate::http::AppState;
use crate::http::error::{ApiError, internal};
use crate::paths::Root;
use crate::update;
use crate::update::Tools;

/// The file a job's report is written to, under the data root: `<data>/update.json`.
///
/// Beside [`update::LOG`] and named for the same reason: the two files are one job's whole record — one machine
/// readable, one human readable. The path is the **route's** to choose (nothing in [`crate::update`] knows it, and the
/// script takes it as `--report`) because it is what a `GET` reads after the process that started the job has been
/// replaced.
pub const REPORT: &str = "update.json";

/// How many of the log's last lines the `GET` answers.
///
/// The report's own fields already carry the line that ended the run — `detail` is the sentence and `gate.failure` the
/// gate's failing case — this is what a run **under way** has to show, and an hour of a gate's output is not something a
/// phone should pull to find the line it wants.
pub const LOG_LINES: usize = 100;

/// How far before the end of the log the `GET` reads to find those lines.
///
/// A window rather than the whole file: a promotion's gate prints for three quarters of an hour, so one run's own log
/// is megabytes by the time it ends.
const LOG_BYTES: u64 = 64 * 1024;

/// What both routes ask of the machine: its install tree, the data root it serves from, and the programs a start runs.
///
/// One value rather than three parameters, because three call sites build it — the two handlers and the tests — and
/// the report path, the log path and the job's argv are the three things that must not be spelled twice. It is built
/// in [`AppState::updater`], beside the state's other wiring, so the shape a test drives is the shape `serve` gives.
#[derive(Debug, Clone)]
pub struct Promotion {
    root: Root,
    data_root: PathBuf,
    tools: Tools,
}

impl Promotion {
    pub(crate) fn new(root: Root, data_root: PathBuf, tools: Tools) -> Self {
        Self {
            root,
            data_root,
            tools,
        }
    }

    /// `<data>/update.json`: the file a job's report is written to and the `GET` reads.
    pub fn report(&self) -> PathBuf {
        self.data_root.join(REPORT)
    }

    /// `<data>/update.log`: the job's output, which [`crate::update`] owns the name of.
    pub fn log(&self) -> PathBuf {
        update::log_path(&self.data_root)
    }

    /// `None` when this machine has a release tree, or the refusal a promotion cannot answer for.
    ///
    /// The tree's existence is the whole test, and [`Root::releases`] is where it would be: a deploy writes it (the
    /// release directory and `current` are the same step's two writes), and a promotion's first act is to switch
    /// `current` inside it. A machine without it has no unit running a release — so there is nothing this request
    /// could restart, and no previous release to put back when the candidate does not answer.
    fn not_deployed(&self) -> Option<ApiError> {
        let releases = self.root.releases();
        (!releases.is_dir()).then(|| ApiError::not_deployed(&releases))
    }

    /// The systemd floor, asked off the request's task: [`update::below_floor`] runs one `systemctl --version` child.
    ///
    /// `None` is a machine that meets the floor **and** a machine whose version could not be measured: unmeasurable is
    /// not below (ADR-0044), so the press goes on and [`update::start`]'s own sentence is what a machine with no
    /// manager gets.
    async fn below_floor(&self) -> Option<ApiError> {
        let tools = self.tools.clone();
        match tokio::task::spawn_blocking(move || update::below_floor(&tools)).await {
            Ok(refusal) => refusal.map(ApiError::systemd_too_old),
            Err(error) => Some(internal("update systemd version", error)),
        }
    }

    /// The gate's own first precondition, asked of the candidate tree's own script:
    /// `<source>/scripts/deploy.sh --check`.
    ///
    /// **`3` is the only answer that refuses** (ADR-0186). A candidate whose lock the image the gate would run in never
    /// vendored cannot pass that gate, so the press is answered now rather than by a job's opening seconds — and the
    /// sentence is the child's own, because the script is where the host act is spelled. Every other status, and a
    /// script that could not be run at all, is a question nobody could put, which refuses nothing (ADR-0044).
    ///
    /// The script is a path in the candidate tree and nothing else of it is here: which image, which lock and which
    /// marker are that project's own (ADR-0127 D3).
    async fn stale_crate_set(&self, source: &Path) -> Option<ApiError> {
        let script = source.join("scripts").join("deploy.sh");
        match tokio::task::spawn_blocking(move || check_crate_set(&script)).await {
            Ok(said) => said.map(ApiError::stale_crate_set),
            Err(error) => Some(internal("update crate set", error)),
        }
    }

    /// Start one pass as the transient user unit, and say what became of the start.
    ///
    /// [`update::start`] blocks on two children, so its caller runs it on the blocking pool; this is the argument
    /// gathering only — the candidate's own `scripts/deploy.sh`, the machine's config file, the install root, the
    /// report path and the commit the press was about.
    fn start(&self, source: &Path, commit: &str) -> Result<update::Answer, String> {
        let command = self.command(source, commit);
        update::start(
            &self.tools,
            &self.data_root,
            &update::Job {
                source,
                command: &command,
            },
        )
    }

    /// The job's command line: the candidate tree's `scripts/deploy.sh --with-gate`, the report path, this machine's
    /// install tree and config file, and the commit the gate has to find on that tree's `master`.
    ///
    /// **The program is a path in the candidate tree and not a verb**, because the script is the machine's lifecycle
    /// and a promotion is one of its runs. `--with-gate` is the phase a press exists for (ADR-0110 D2), `--report` is
    /// the file [`Promotion::last`] answers, and `--commit` is what makes the script refuse a `master` that moved
    /// between this route's five `git` reads and the job's own.
    ///
    /// `--config` and `--root` are passed explicitly rather than left to the environment and to `HOLOSMITH_ROOT`,
    /// because a job is a unit of the user manager: it inherits neither this process's flags nor its working
    /// directory, and a promotion that read a different config from the one `serve` is serving would build a
    /// candidate this machine never described.
    fn command(&self, source: &Path, commit: &str) -> Vec<OsString> {
        let script = source.join("scripts").join("deploy.sh");
        let mut command = vec![script.into_os_string(), OsString::from("--with-gate")];
        let arguments: [(&str, PathBuf); 3] = [
            ("--report", self.report()),
            ("--root", self.root.path().to_path_buf()),
            ("--config", self.root.config_file()),
        ];
        for (flag, value) in arguments {
            command.push(OsString::from(flag));
            command.push(value.into_os_string());
        }
        command.push(OsString::from("--commit"));
        command.push(OsString::from(commit));
        command
    }

    /// The last job: the report file's own object, plus the log's last lines.
    ///
    /// The report is relayed as the JSON it is rather than parsed into a second type, and `log` is the one key added
    /// because it is the one fact the report cannot hold: its lines go to a file the job's output is written to.
    fn last(&self) -> Result<Value, Reading> {
        let report = self.report();
        let text = match std::fs::read(&report) {
            Ok(text) => text,
            // No report is not a failure: no promotion has run since this data root was made, which is a machine
            // with nothing to answer rather than one that is broken.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(Reading::Nothing);
            }
            Err(error) => return Err(Reading::Broken(read_failure(&report, &error))),
        };
        let Value::Object(mut answer) = serde_json::from_slice(&text)
            .map_err(|error| Reading::Broken(parse_failure(&report, &error)))?
        else {
            return Err(Reading::Broken(format!(
                "{} does not hold a JSON object, so it is not a report any run wrote",
                report.display()
            )));
        };
        let log = self.log();
        let lines = tail(&log).map_err(|error| Reading::Broken(read_failure(&log, &error)))?;
        // The path is rendered rather than embedded: `json!` converts through `serde_json::to_value(...).unwrap()`,
        // and `Path`'s `Serialize` errors on a data root that is not valid UTF-8 — which is a `--data-dir` this tree
        // tests and accepts. `read_failure` spells a path the same way.
        answer.insert(
            "log".to_string(),
            json!({ "path": log.display().to_string(), "lines": lines }),
        );
        Ok(Value::Object(answer))
    }
}

/// Answer `POST /api/update`: `202 {job, since}`, or one of the eight refusals the module's header lists.
pub(crate) async fn start(state: &AppState, body: Result<Bytes, BytesRejection>) -> Response {
    let body = match body {
        Ok(body) => body,
        // Every rejection — a body hyper could not buffer, or one over axum's 2 MiB default — is this request's
        // `bad_body`, for the reason the create maps its own.
        Err(_) => return ApiError::bad_update_body().into_response(),
    };
    let commit = match commit_of(&body) {
        Ok(commit) => commit,
        Err(error) => return error.into_response(),
    };
    // The role and then the machine's switch, before anything about a tree is asked: a machine that starts no
    // promotion for itself makes every question after these unnecessary, and a machine whose file wrote the kill switch
    // refuses here (ADR-0112).
    if let Some(refusal) = promotable(&state.config) {
        return refusal.into_response();
    }
    let promotion = state.updater();
    if let Some(refusal) = promotion.not_deployed() {
        return refusal.into_response();
    }
    // The floor the job's two `truncate:` properties need, before the candidate's five `git` children: a machine under it
    // cannot promote whatever the tree says, and this is the refusal that names the version rather than letting
    // `systemd-run` refuse the properties later ([`update::FLOOR`]).
    if let Some(refusal) = promotion.below_floor().await {
        return refusal.into_response();
    }
    let candidate = match resolve_candidate(&state.config).await {
        Ok(candidate) => candidate,
        Err(error) => return error.into_response(),
    };
    // The token, not a vouch: the page rendered `master`'s commit and the request carried it back, so this refuses a
    // press about a tree that moved while the page was open. It travels to the job as well, because the script's own
    // gate reads the same `master` minutes later.
    if let Some(stale) = candidate.stale(&commit) {
        return ApiError::stale_candidate(stale.to_string()).into_response();
    }
    // The gate's own first precondition, before the unit exists (ADR-0186): one child, the candidate tree's own
    // `scripts/deploy.sh --check`, whose `3` is the one answer that refuses. It is the last question and it comes
    // before the clock below, because a press this machine refuses is not one it accepted.
    if let Some(refusal) = promotion.stale_crate_set(&candidate.source).await {
        return refusal.into_response();
    }
    // The acceptance's instant, taken before the unit is asked for: the `202` names when this machine took the
    // press, and the report names when the job's own pass began.
    let since = clock::unix_now();
    let source = candidate.source;
    let started = tokio::task::spawn_blocking(move || promotion.start(&source, &commit)).await;
    match started {
        Ok(Ok(update::Answer::Started { unit, .. })) => {
            (StatusCode::ACCEPTED, Json(Accepted { job: unit, since })).into_response()
        }
        Ok(Ok(update::Answer::AlreadyRunning { unit, log })) => {
            ApiError::update_running(unit, &log).into_response()
        }
        Ok(Err(said)) => {
            // The machine's failure and not the request's: no `systemd-run`, or a manager that could not answer. The
            // sentence names the child and what its absence means, and the log line keeps it beside the boot's.
            tracing::warn!(
                target: "holosmith::http",
                %said,
                "a promotion could not be started"
            );
            ApiError::update_not_started(said).into_response()
        }
        Err(error) => internal("update start", error).into_response(),
    }
}

/// Answer `GET /api/update`: the last job, or the envelope when there is none to read.
pub(crate) async fn last(state: &AppState) -> Response {
    match state.updater().last() {
        Ok(answer) => (StatusCode::OK, Json(answer)).into_response(),
        Err(Reading::Nothing) => ApiError::no_promotion().into_response(),
        // A file this machine wrote and cannot read back is a machine problem: the detail goes to the log, and the
        // client gets ADR-0008's one sentence.
        Err(Reading::Broken(said)) => internal("update report", said).into_response(),
    }
}

/// Answer `GET /api/update/candidate`: the commit a press would make live, or the refusal a press would get.
///
/// It asks the same questions the `POST` asks, in the same order and of the same functions — [`promotable`] and then
/// [`resolve_candidate`] — because a page that was told "here is what a press would do" by a machine that would refuse
/// the press would be drawing a button for a `403`. The release tree is **not** one of them: a machine that has not
/// deployed has nothing to *switch*, which is a fact about a press, and the page's job is to say what the candidate
/// is.
///
/// It is a route rather than a field on `GET /api/update` for the reason the module's header gives: that `GET` is
/// polled while a job runs, and this answer costs five `git` children.
pub(crate) async fn candidate(state: &AppState) -> Response {
    if let Some(refusal) = promotable(&state.config) {
        return refusal.into_response();
    }
    match resolve_candidate(&state.config).await {
        Ok(candidate) => (StatusCode::OK, Json(CandidateBody::of(&candidate))).into_response(),
        Err(error) => error.into_response(),
    }
}

/// The two questions a promotion asks before it reads any file: the role, and then the machine's switch.
///
/// One function because two routes ask them — the `POST` before it looks at the release tree, and the `GET
/// /api/update/candidate` before it looks at the checkout — and because the order is the answer: a `hub` is refused
/// as a `hub` whatever its config says, since a hub has no release tree and no Docker for the gate's container.
fn promotable(config: &Config) -> Option<ApiError> {
    if config.role == Role::Hub {
        return Some(ApiError::hub_cannot_promote());
    }
    (!config.update.enabled).then(ApiError::update_disabled)
}

/// The commit a promotion would make live, or the `404 no_candidate` a press would answer.
///
/// [`candidate::resolve`] is five `git` children, so it goes to the blocking pool: a request path must not park a
/// runtime worker on one, and the config is cloned for it the way the host registry's probe clones it.
async fn resolve_candidate(config: &Config) -> Result<candidate::Candidate, ApiError> {
    let config = config.clone();
    match tokio::task::spawn_blocking(move || candidate::resolve(&config)).await {
        Ok(Ok(candidate)) => Ok(candidate),
        Ok(Err(refusal)) => Err(ApiError::no_candidate(refusal.to_string())),
        Err(error) => Err(internal("update candidate", error)),
    }
}

/// The candidate tree's answer to `scripts/deploy.sh --check`: the sentence when it answered
/// [`STALE_CRATE_SET_EXIT`], and `None` for every other ending.
///
/// One child and one code read. A script that is not there or cannot be run, and an older checkout that answers
/// `--check` with its own misuse (`2`), are not answers about the tree, so they refuse nothing —
/// [`update::below_floor`]'s rule for a fact nobody measured (ADR-0044). A `3` that printed nothing still carries a
/// sentence, because a refusal with no message is not one a page can act on.
fn check_crate_set(script: &Path) -> Option<String> {
    let output = std::process::Command::new(script)
        .arg("--check")
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    if output.status.code() != Some(STALE_CRATE_SET_EXIT) {
        return None;
    }
    let said = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Some(if said.is_empty() {
        format!(
            "{} --check answered {STALE_CRATE_SET_EXIT} and printed nothing, and that code is a lock the image the \
             gate would run in never vendored: fetch the candidate tree's locks on a host that has a registry \
             (`cargo fetch --locked` there), rebuild this project's image from that tree (`holosmith image build \
             holosmith --force`), and press again",
            script.display()
        )
    } else {
        said
    })
}

/// What `scripts/deploy.sh --check` answers for a candidate that cannot be verified on this machine: a lock the image
/// the gate would run in never vendored. One number, read on both sides of the seam — the script's own exit status and
/// the route's translation of it (ADR-0127, ADR-0186).
const STALE_CRATE_SET_EXIT: i32 = 3;

/// What `GET /api/update/candidate` answers: a [`candidate::Candidate`] with its checkout rendered.
///
/// The three fields are the candidate's own, and `source` is a `String` rather than the `PathBuf` it is: a checkout
/// whose path is not valid UTF-8 is one `[update] source` this tree accepts, and `Path`'s `Serialize` errors on it —
/// which would turn a `GET` into a `500` rather than an answer about a tree. The `GET /api/update` renders the log's
/// path the same way and for the same reason.
#[derive(Debug, Serialize)]
struct CandidateBody {
    /// The checkout `[update] source` names, as it prints.
    source: String,
    /// `master`'s commit: the token a press carries back, so a tree that moved is a `422` and not a promotion.
    commit: String,
    /// `git describe --tags --always`'s answer: the name `releases/<tag>/` will get.
    tag: String,
}

impl CandidateBody {
    fn of(candidate: &candidate::Candidate) -> Self {
        Self {
            source: candidate.source.display().to_string(),
            commit: candidate.commit.clone(),
            tag: candidate.tag.clone(),
        }
    }
}

/// The `202`'s body: the unit systemd now holds, and the instant this machine accepted the press.
#[derive(Debug, Serialize)]
struct Accepted {
    /// [`update::UNIT_NAME`]: the transient unit's name, which is also the lock that makes two presses one promotion.
    job: &'static str,
    /// When this machine accepted the start, in unix seconds.
    ///
    /// The report's own `since` is when the job's pass began, a moment later; a client renders that one, from the
    /// `GET`.
    since: i64,
}

/// Why a `GET` has no report to answer: no job has run, or the machine's own file is not what a run writes.
#[derive(Debug)]
enum Reading {
    /// The report file is not there: no promotion has run since this machine's data root was made.
    Nothing,
    /// The report or the log could not be read as what a run writes.
    Broken(String),
}

/// The body's one field, and no other: `{commit}`.
const FIELDS: [&str; 1] = ["commit"];

/// Read the body as JSON and take its one field: the commit the page was rendered from.
///
/// A `commit` this build cannot compare is not the body's shape — comparing it is what
/// [`candidate::Candidate::stale`] does, and a request naming a commit `master` does not is the `422` that check
/// answers. What the shape refuses is a body with no `commit`, one that is not a string, and one that carries a field
/// this route does not read.
fn commit_of(bytes: &[u8]) -> Result<String, ApiError> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| ApiError::bad_update_body())?;
    let object = value.as_object().ok_or_else(ApiError::bad_update_body)?;
    if object.keys().any(|field| !FIELDS.contains(&field.as_str())) {
        return Err(ApiError::unknown_field());
    }
    object
        .get("commit")
        .and_then(Value::as_str)
        .filter(|commit| !commit.is_empty())
        .map(str::to_string)
        .ok_or_else(ApiError::bad_update_body)
}

/// The last [`LOG_LINES`] lines of `path`, read from at most [`LOG_BYTES`] before its end.
///
/// A window read rather than the whole file, because a gate's output is megabytes by the end of its own run; the
/// window's first line is dropped when the read began inside it, since half a line is not one of the log's. A file that
/// is not there is no lines rather than a refusal: a job that was refused before it could write anything has an empty
/// log, and a report without one is still an answer.
fn tail(path: &Path) -> std::io::Result<Vec<String>> {
    let mut file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let length = file.metadata()?.len();
    let from = length.saturating_sub(LOG_BYTES);
    if from > 0 {
        file.seek(SeekFrom::Start(from))?;
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    // Lossy rather than strict: a container's output is bytes, and one that is not UTF-8 must not make the whole log
    // unreadable — the rule `scripts/deploy.sh` keeps for the same stream, where a child's bytes go to the log raw.
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if from > 0
        && let Some(boundary) = text.find('\n')
    {
        text.drain(..=boundary);
    }
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    if lines.last().is_some_and(String::is_empty) {
        // The file ends with a newline, so the last element is not a line.
        lines.pop();
    }
    if lines.len() > LOG_LINES {
        lines.drain(..lines.len() - LOG_LINES);
    }
    Ok(lines)
}

/// One sentence for a file of this machine's that could not be read.
fn read_failure(path: &Path, error: &std::io::Error) -> String {
    format!(
        "{} could not be read ({error}), so the last promotion on this machine cannot be answered from it",
        path.display()
    )
}

/// One sentence for a report that is not the JSON object a run writes.
fn parse_failure(path: &Path, error: &serde_json::Error) -> String {
    format!(
        "{} is not the JSON object a run writes there ({error}), so the last promotion on this machine cannot be \
         answered from it",
        path.display()
    )
}

/// Whether a job's command line names a word, for a test that asserts the argv without building one.
#[cfg(test)]
fn words(command: &[OsString]) -> Vec<String> {
    command
        .iter()
        .map(|word| word.to_string_lossy().into_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::fs::PermissionsExt;

    /// A promotion over a scratch root and data root, with the programs at a name no machine has: every test here
    /// reads or builds, and none of them starts a process.
    fn promotion(label: &str) -> (crate::sql::guard::TempDir, Promotion) {
        let directory = crate::sql::guard::TempDir::new(label);
        let root = Root::resolve(Some(directory.path().to_path_buf()), None);
        let promotion = Promotion::new(root, directory.path().join("data"), Tools::default());
        std::fs::create_dir_all(promotion.data_root.clone()).expect("a data root");
        (directory, promotion)
    }

    /// The same promotion with its manager a stand-in: a `systemctl` that prints `said` and exits 0, which is one
    /// child whose whole answer is what `systemctl --version`'s first line says.
    fn promotion_with_manager(label: &str, said: &str) -> (crate::sql::guard::TempDir, Promotion) {
        let directory = crate::sql::guard::TempDir::new(label);
        let manager = directory.path().join("systemctl");
        std::fs::write(&manager, format!("#!/bin/sh\nprintf '%s\\n' \"{said}\"\n"))
            .expect("the stand-in is writable");
        std::fs::set_permissions(&manager, std::fs::Permissions::from_mode(0o755))
            .expect("the stand-in is executable");
        let root = Root::resolve(Some(directory.path().to_path_buf()), None);
        let promotion = Promotion::new(
            root,
            directory.path().join("data"),
            Tools {
                systemctl: manager,
                ..Tools::default()
            },
        );
        std::fs::create_dir_all(promotion.data_root.clone()).expect("a data root");
        (directory, promotion)
    }

    /// One JSON object as the file writes it, so an assertion reads the same bytes the route does.
    fn value(text: &str) -> Value {
        serde_json::from_str(text).expect("one JSON object")
    }

    /// The two files are the data root's, both of them: a route that wrote its report somewhere else would answer a
    /// `GET` from a different file than the job it started writes.
    #[test]
    fn the_report_and_the_log_are_the_data_roots_two_files() {
        let (_directory, promotion) = promotion("update-paths");
        assert_eq!(promotion.report(), promotion.data_root.join(REPORT));
        assert_eq!(
            promotion.log(),
            crate::update::log_path(&promotion.data_root),
            "the log the route reads is not the one the launcher writes"
        );
        assert_eq!(
            promotion.log().file_name().and_then(OsStr::to_str),
            Some(crate::update::LOG)
        );
    }

    /// The job's argv: the candidate tree's own `scripts/deploy.sh --with-gate`, and then the report path this route
    /// answers, the install tree and config `serve` was given, and the commit the press carried — spelled with the
    /// state's values, because a unit inherits neither this process's flags nor its directory. The verb word `update`
    /// is not one of them: a promotion is a run of the script.
    #[test]
    fn the_job_is_the_candidates_script_with_this_machines_config_root_and_report() {
        let (_directory, promotion) = promotion("update-argv");
        let source = Path::new("/src/checkout");
        let command = promotion.command(source, "0f1e2d3c");
        assert_eq!(
            words(&command),
            vec![
                "/src/checkout/scripts/deploy.sh".to_string(),
                "--with-gate".to_string(),
                "--report".to_string(),
                promotion.report().display().to_string(),
                "--root".to_string(),
                promotion.root.path().display().to_string(),
                "--config".to_string(),
                promotion.root.config_file().display().to_string(),
                "--commit".to_string(),
                "0f1e2d3c".to_string(),
            ],
            "the job's command line is not the one a promotion needs"
        );
        assert!(
            !words(&command).iter().any(|word| word == "update"),
            "the job still names a verb: {:?}",
            words(&command)
        );
    }

    /// No release tree is `409 not_deployed`, and one is not; the test's own root holds neither until it writes one.
    #[test]
    fn a_machine_with_no_release_tree_is_refused_before_anything_starts() {
        let (_directory, promotion) = promotion("update-deployed");
        let refusal = promotion
            .not_deployed()
            .expect("a root with no releases is not deployed");
        assert_eq!(refusal.status, StatusCode::CONFLICT);
        assert_eq!(refusal.body.code, crate::http::error::NOT_DEPLOYED);
        assert!(
            refusal
                .body
                .message
                .contains(&promotion.root.releases().display().to_string()),
            "the refusal does not name the tree it did not find: {}",
            refusal.body.message
        );
        assert!(
            refusal.body.message.contains("scripts/deploy.sh"),
            "the refusal does not name the repair: {}",
            refusal.body.message
        );

        std::fs::create_dir_all(promotion.root.releases()).expect("a release tree");
        assert!(promotion.not_deployed().is_none());
    }

    /// The floor is the route's own refusal: a manager below it is `409 systemd_too_old` carrying
    /// [`crate::update::below_floor`]'s sentence unchanged, one at or above it refuses nothing, and one that answered
    /// nothing refuses nothing either — the press goes on to what the next step says.
    #[tokio::test]
    async fn a_manager_below_the_floor_is_the_routes_own_refusal() {
        use crate::http::error::SYSTEMD_TOO_OLD;
        let (_below, promotion) =
            promotion_with_manager("update-floor-below", "systemd 239 (239-1)");
        let refusal = promotion
            .below_floor()
            .await
            .expect("a 239 cannot promote and the route must say so");
        assert_eq!(refusal.status, StatusCode::CONFLICT);
        assert_eq!(refusal.body.code, SYSTEMD_TOO_OLD);
        assert!(
            refusal.body.message.contains("version 239"),
            "the refusal does not name the version it found: {}",
            refusal.body.message
        );
        assert_eq!(
            refusal.body.message,
            crate::update::below_floor(&promotion.tools).expect("239 is below the floor"),
            "the route worded the sentence itself"
        );

        let (_meets, promotion) =
            promotion_with_manager("update-floor-meets", "systemd 255 (255.4-1ubuntu8.18)");
        assert!(promotion.below_floor().await.is_none());

        // Nothing on stdout is nothing measured: a manager that could not answer refuses no press (ADR-0044).
        let (_empty, promotion) = promotion_with_manager("update-floor-unmeasured", "");
        assert!(promotion.below_floor().await.is_none());
    }

    /// A stand-in for the candidate tree's `scripts/deploy.sh`: it records its argv in `ran`, says one line on stderr
    /// and exits `status`. One child, so the argv is what the route is asserted to have asked it with.
    fn candidate_script(source: &Path, ran: &Path, status: i32, said: &str) -> PathBuf {
        let script = source.join("scripts").join("deploy.sh");
        std::fs::create_dir_all(script.parent().expect("a scripts directory"))
            .expect("the candidate tree is writable");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\n{{ printf '%s\\n' \"$@\"; }} >\"{}\"\nprintf '%s\\n' \"{said}\" >&2\nexit {status}\n",
                ran.display()
            ),
        )
        .expect("the stand-in is writable");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("the stand-in is executable");
        source.to_path_buf()
    }

    /// The crate set is the candidate tree's own script's answer, and it is the only refusal in the family that is a
    /// measurement (ADR-0186): asked with `--check`, `3` refuses the press in the child's own sentence, and every other
    /// ending — including a tree whose script is not there — is a question nobody could put and refuses nothing
    /// (ADR-0044).
    #[tokio::test]
    async fn only_the_candidates_own_three_refuses_the_press() {
        use crate::http::error::STALE_CRATE_SET;
        let (_directory, promotion) = promotion("update-crate-set");
        let scratch = crate::sql::guard::TempDir::new("update-crate-set-tree");
        let said =
            "a lock the candidate tree carries is not the one the image vendored: rebuild it";

        let ran = scratch.path().join("deploy.argv");
        let source = candidate_script(&scratch.path().join("stale"), &ran, 3, said);
        let refusal = promotion
            .stale_crate_set(&source)
            .await
            .expect("a 3 is the crate set and the route must say so");
        assert_eq!(refusal.status, StatusCode::CONFLICT);
        assert_eq!(refusal.body.code, STALE_CRATE_SET);
        assert_eq!(
            refusal.body.message, said,
            "the route worded the script's sentence itself"
        );
        assert_eq!(
            std::fs::read_to_string(&ran)
                .expect("the stand-in recorded its argv")
                .lines()
                .collect::<Vec<_>>(),
            vec!["--check"],
            "the question is not the one `scripts/deploy.sh` answers"
        );

        // A `3` that printed nothing still carries a sentence, and it names the host act: a refusal with no message is
        // not one a page can act on.
        let empty = scratch.path().join("silent");
        let source = candidate_script(&empty, &scratch.path().join("silent.argv"), 3, "");
        let silence = promotion
            .stale_crate_set(&source)
            .await
            .expect("a silent 3 is still the crate set");
        assert!(
            silence
                .body
                .message
                .contains("holosmith image build holosmith --force")
                && silence.body.message.contains("cargo fetch --locked"),
            "the composed sentence does not name the host act: {}",
            silence.body.message
        );

        // Every other ending, and no script at all: the press goes on to what the next step says about the machine.
        for (label, status, sentence) in [
            ("passthrough", 0, "nothing stale here"),
            ("misuse", 2, "unknown argument: --check"),
            ("nodocker", 127, "docker: not found"),
        ] {
            let tree = scratch.path().join(label);
            let source = candidate_script(&tree, &tree.join("argv"), status, sentence);
            assert!(
                promotion.stale_crate_set(&source).await.is_none(),
                "{label}: an ending that is not 3 refused the press"
            );
        }
        let nowhere = scratch.path().join("no-script-at-all");
        std::fs::create_dir_all(&nowhere).expect("a tree with no scripts directory");
        assert!(
            promotion.stale_crate_set(&nowhere).await.is_none(),
            "a candidate tree with no script refused the press"
        );
    }

    /// The `GET` relays the report's own object and adds the log's lines: the report's state and `since` are what a
    /// client switches on, and the added key is the one fact the report cannot hold.
    #[test]
    fn the_last_job_is_the_reports_object_plus_the_logs_lines() {
        let (_directory, promotion) = promotion("update-last");
        std::fs::write(
            promotion.report(),
            "{\"state\":\"running\",\"since\":1700000000,\"candidate\":null,\"gate\":null,\
             \"artifact\":null,\"steps\":[],\"detail\":null}\n",
        )
        .expect("a report");
        std::fs::write(
            promotion.log(),
            "update: candidate: abc at ded\nupdate: gate: started\n",
        )
        .expect("a log");

        let answer = promotion.last().expect("a report file is an answer");
        assert_eq!(answer["state"], "running");
        assert_eq!(answer["since"], 1_700_000_000u64);
        assert!(answer["candidate"].is_null());
        assert_eq!(answer["log"]["path"], promotion.log().display().to_string());
        assert_eq!(
            answer["log"]["lines"],
            value("[\"update: candidate: abc at ded\",\"update: gate: started\"]"),
            "the log's lines are not the file's"
        );
    }

    /// A refusal's `gate.repair` is relayed as the file wrote it: the route answers the report's own JSON and names no
    /// field of it, so the object `scripts/deploy.sh` derives — the class, the case, its tier, the two commands and the
    /// verb — reaches the app with nothing dropped or re-typed (ADR-0175, ADR-0177).
    #[test]
    fn the_refusals_repair_crosses_the_route_as_the_file_wrote_it() {
        let (_directory, promotion) = promotion("update-repair");
        let repair = "{\"class\":\"machine state\",\"case\":null,\"replay\":null,\"verb\":\"holosmith image build holosmith --force\"}";
        std::fs::write(
            promotion.report(),
            format!(
                "{{\"state\":\"refused\",\"since\":1700000000,\"candidate\":null,\"gate\":{{\"command\":\"/src/scripts/verify-in-container.sh\",\"image\":\"x\",\"exit_code\":3,\"ending\":\"stale crate set\",\"skips\":0,\"skipped\":[],\"failure\":null,\"repair\":{repair}}},\"artifact\":null,\"steps\":[],\"detail\":null}}\n"
            ),
        )
        .expect("a report");

        let answer = promotion.last().expect("a report file is an answer");
        assert_eq!(answer["gate"]["repair"], value(repair));
        assert_eq!(
            answer["gate"]["repair"]["verb"],
            "holosmith image build holosmith --force"
        );
    }

    /// A machine that has run nothing answers nothing rather than an empty job; a report that is not a JSON object is
    /// the machine's own file being wrong, which is a different answer.
    #[test]
    fn a_missing_report_is_nothing_to_answer_and_a_broken_one_is_a_sentence() {
        let (_directory, promotion) = promotion("update-reading");
        assert!(matches!(promotion.last(), Err(Reading::Nothing)));

        std::fs::write(promotion.report(), "not json at all").expect("a broken report");
        match promotion.last() {
            Err(Reading::Broken(said)) => {
                assert!(
                    said.contains(&promotion.report().display().to_string()),
                    "the sentence does not name the file: {said}"
                );
            }
            _ => panic!("a file that is not a report is not nothing"),
        }

        // A JSON value that is not an object is the same answer: a run writes one object and nothing else.
        std::fs::write(promotion.report(), "[1, 2, 3]\n").expect("a list, not a report");
        assert!(matches!(promotion.last(), Err(Reading::Broken(_))));
    }

    /// The log's path is rendered rather than embedded: `json!` converts through `serde_json::to_value(...).unwrap()`,
    /// and a `Path` whose bytes are not valid UTF-8 is an `Err` there — a `--data-dir` this tree accepts and tests
    /// (`config`'s `a_data_dir_that_is_not_utf8_is_still_a_path`). A `GET` on such a machine answers; it does not
    /// panic the request.
    #[test]
    fn a_data_root_that_is_not_utf8_is_answered_rather_than_panicked_on() {
        use std::os::unix::ffi::OsStringExt;
        let directory = crate::sql::guard::TempDir::new("update-not-utf8");
        let data_root = directory
            .path()
            .join(std::ffi::OsString::from_vec(vec![b'd', 0xff, b'x']));
        std::fs::create_dir_all(&data_root)
            .expect("a data root that is not UTF-8 is still a directory");
        let promotion = Promotion::new(
            Root::resolve(Some(directory.path().to_path_buf()), None),
            data_root,
            Tools::default(),
        );
        std::fs::write(
            promotion.report(),
            "{\"state\":\"refused\",\"since\":1700000000,\"candidate\":null,\"gate\":null,\
             \"artifact\":null,\"steps\":[],\"detail\":null}\n",
        )
        .expect("a report");

        let answer = promotion.last().expect("a report file is an answer");
        assert_eq!(answer["state"], "refused");
        assert!(
            answer["log"]["path"].is_string(),
            "the log's path is not a string: {}",
            answer["log"]["path"]
        );
    }

    /// The log's tail keeps the last lines and drops a line the window cut in half — and a log longer than the line
    /// cap answers the cap, because a phone asking how a run is going does not need its first hour.
    #[test]
    fn the_logs_tail_is_its_last_lines_and_never_half_of_one() {
        let directory = crate::sql::guard::TempDir::new("update-tail");
        let log = directory.path().join("update.log");

        assert!(
            tail(&log).expect("no log is no lines").is_empty(),
            "a log that is not there answered lines"
        );

        let many: String = (0..LOG_LINES + 10)
            .map(|index| format!("line {index}\n"))
            .collect();
        std::fs::write(&log, &many).expect("a log");
        let lines = tail(&log).expect("a log is readable");
        assert_eq!(lines.len(), LOG_LINES);
        assert_eq!(lines[0], format!("line {}", 10));
        assert_eq!(lines[LOG_LINES - 1], format!("line {}", LOG_LINES + 9));

        // A window that begins inside a line: the first entry is not a line of the log.
        let padding = "x".repeat(LOG_BYTES as usize);
        std::fs::write(&log, format!("{padding}\nafter the window\n")).expect("a wide log");
        assert_eq!(
            tail(&log).expect("a log is readable"),
            vec!["after the window".to_string()],
            "the window's first, half-read line was answered as one of the log's"
        );
    }

    /// The refusals' codes, as one table: a client switches on these, so the status and the word cannot drift from
    /// what the route's header says it answers.
    #[test]
    fn every_refusal_is_the_status_and_the_code_its_sentence_names() {
        use crate::http::error::{
            BAD_BODY, INTERNAL, NO_CANDIDATE, NOT_DEPLOYED, NOT_FOUND, STALE_CANDIDATE,
            STALE_CRATE_SET, SYSTEMD_TOO_OLD, UPDATE_DISABLED, UPDATE_RUNNING,
        };
        let cases = [
            (
                ApiError::bad_update_body(),
                StatusCode::UNPROCESSABLE_ENTITY,
                BAD_BODY,
            ),
            (
                ApiError::hub_cannot_promote(),
                StatusCode::FORBIDDEN,
                UPDATE_DISABLED,
            ),
            (
                ApiError::update_disabled(),
                StatusCode::FORBIDDEN,
                UPDATE_DISABLED,
            ),
            (
                ApiError::not_deployed(Path::new("/root/releases")),
                StatusCode::CONFLICT,
                NOT_DEPLOYED,
            ),
            (
                ApiError::systemd_too_old("systemd 239"),
                StatusCode::CONFLICT,
                SYSTEMD_TOO_OLD,
            ),
            (
                ApiError::stale_crate_set("a lock the image never vendored"),
                StatusCode::CONFLICT,
                STALE_CRATE_SET,
            ),
            (
                ApiError::no_candidate("no candidate"),
                StatusCode::NOT_FOUND,
                NO_CANDIDATE,
            ),
            (
                ApiError::stale_candidate("stale"),
                StatusCode::UNPROCESSABLE_ENTITY,
                STALE_CANDIDATE,
            ),
            (
                ApiError::update_running("holosmith-update", Path::new("/data/update.log")),
                StatusCode::CONFLICT,
                UPDATE_RUNNING,
            ),
            (ApiError::no_promotion(), StatusCode::NOT_FOUND, NOT_FOUND),
            (
                ApiError::update_not_started("no systemd-run"),
                StatusCode::INTERNAL_SERVER_ERROR,
                INTERNAL,
            ),
        ];
        for (error, status, code) in cases {
            assert_eq!(error.status, status, "{code}");
            assert_eq!(error.body.code, code);
        }

        // Two codes carry two sentences, and the sentence is the only thing that differs.
        assert_ne!(
            ApiError::update_disabled().body.message,
            ApiError::hub_cannot_promote().body.message,
            "the config's refusal and the role's refusal share one sentence"
        );
        assert!(
            ApiError::hub_cannot_promote().body.message.contains("hub"),
            "the role's refusal does not say whose fact it is"
        );
        // A `409 update_running` is what a client acts on, so it names the unit and the file it can read.
        let running = ApiError::update_running("holosmith-update", Path::new("/data/update.log"));
        assert!(running.body.message.contains("holosmith-update"));
        assert!(running.body.message.contains("/data/update.log"));
    }

    /// The body's shape: `commit` and nothing else. A body that is not an object, one with no `commit`, an empty one,
    /// and one with a second field are four different mistakes with the two codes the create's body already uses.
    #[test]
    fn the_body_is_one_commit_and_no_other_field() {
        use crate::http::error::{BAD_BODY, UNKNOWN_FIELD};
        assert_eq!(
            commit_of(br#"{"commit":"0f1e2d"}"#).expect("one commit is the body"),
            "0f1e2d"
        );
        for (body, code) in [
            ("not json", BAD_BODY),
            ("[]", BAD_BODY),
            ("{}", BAD_BODY),
            (r#"{"commit":""}"#, BAD_BODY),
            (r#"{"commit":7}"#, BAD_BODY),
            (r#"{"commit":null}"#, BAD_BODY),
            (r#"{"commit":"0f1e2d","digest":"abc"}"#, UNKNOWN_FIELD),
        ] {
            let error = commit_of(body.as_bytes()).expect_err("the body is refused");
            assert_eq!(error.body.code, code, "{body}");
        }
        assert!(
            !ApiError::bad_update_body().body.message.contains("digest"),
            "the sentence offers a field the request must not carry"
        );
    }

    /// The candidate route asks the same first two questions as the `POST`, in the same order: the role, then the
    /// switch. A hub is a hub whatever its config says, and a machine whose file turned the switch off is refused as
    /// one — the two are different sentences with one code, which is why the order is measured by which sentence comes
    /// back.
    #[test]
    fn the_role_is_asked_before_the_switch() {
        use crate::http::error::UPDATE_DISABLED;
        assert!(
            Config::default().update.enabled,
            "the switch is off by default, so a machine would have to opt in"
        );
        let off = Config {
            update: crate::config::Update {
                enabled: false,
                source: None,
            },
            ..Config::default()
        };

        let refused = promotable(&off).expect("a machine whose switch is off refuses a promotion");
        assert_eq!(refused.status, StatusCode::FORBIDDEN);
        assert_eq!(refused.body.code, UPDATE_DISABLED);
        assert_eq!(
            refused.body.message,
            ApiError::update_disabled().body.message
        );

        let hub = Config {
            role: Role::Hub,
            ..Config::default()
        };
        let refused = promotable(&hub).expect("a hub refuses a promotion");
        assert_eq!(
            refused.body.message,
            ApiError::hub_cannot_promote().body.message,
            "a hub whose file writes `[update] enabled = false` was refused as a config rather than as a hub"
        );

        let server = Config {
            role: Role::Server,
            update: crate::config::Update {
                enabled: true,
                source: None,
            },
            ..Config::default()
        };
        assert!(
            promotable(&server).is_none(),
            "a server that turned the switch on is refused before its candidate is read"
        );
    }

    /// The candidate's own three fields, and a checkout whose path is not UTF-8 answered rather than panicked on: the
    /// `Path`'s `Serialize` errors on one, which would turn a `GET` into a `500` about a tree that is fine.
    #[test]
    fn the_candidate_is_three_fields_and_a_path_that_is_not_utf8_is_still_an_answer() {
        use std::os::unix::ffi::OsStringExt;
        let candidate = candidate::Candidate {
            source: PathBuf::from(std::ffi::OsString::from_vec(vec![b'/', b's', 0xff])),
            commit: "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c".to_string(),
            tag: "v0.1.0".to_string(),
        };
        let answer =
            serde_json::to_value(CandidateBody::of(&candidate)).expect("the body serializes");
        assert_eq!(
            answer,
            serde_json::json!({
                "source": candidate.source.display().to_string(),
                "commit": "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c",
                "tag": "v0.1.0",
            })
        );
        assert!(
            answer["source"].is_string(),
            "the checkout is not a string: {}",
            answer["source"]
        );
    }

    /// A clean `master` checkout is the candidate the route answers, and a machine whose `[update] source` names no
    /// checkout is the `404` a press would get. Three `git` children of the test's own rather than `tests/support`'s
    /// helpers: this is the route's mapping, and the `POST`'s own surface is measured in `tests/update.rs`.
    #[tokio::test]
    async fn a_clean_master_checkout_is_the_candidates_commit_and_tag() {
        use crate::http::error::NO_CANDIDATE;
        let directory = crate::sql::guard::TempDir::new("update-candidate");
        let source = directory.path().join("src");
        std::fs::create_dir_all(&source).expect("a checkout directory");
        git(&source, &["init", "--quiet", "-b", "master"]);
        git(
            &source,
            &[
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                "the first commit",
            ],
        );
        let config = Config {
            role: Role::Server,
            update: crate::config::Update {
                enabled: true,
                source: Some(source.clone()),
            },
            ..Config::default()
        };

        let candidate = resolve_candidate(&config)
            .await
            .expect("a clean checkout on `master` is a candidate");
        assert_eq!(candidate.source, source);
        assert_eq!(candidate.commit, git(&source, &["rev-parse", "HEAD"]));
        assert_eq!(
            candidate.tag,
            git(&source, &["describe", "--tags", "--always"]),
            "the tag is not the one the release directory will be named after"
        );

        // No `[update] source` at all: the press's own `404`, with the refusal's sentence rather than a new one.
        let error = resolve_candidate(&Config {
            role: Role::Server,
            ..Config::default()
        })
        .await
        .expect_err("a machine with no source has no candidate");
        assert_eq!(error.status, StatusCode::NOT_FOUND);
        assert_eq!(error.body.code, NO_CANDIDATE);
        assert_eq!(
            error.body.message,
            candidate::Refusal::NoCandidate.to_string(),
            "the route worded the refusal itself"
        );
    }

    /// `git` in a test's own directory, with an identity on every call so a commit needs no repository configuration.
    fn git(dir: &Path, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=holosmith-test",
                "-c",
                "user.email=test@example",
            ])
            .args(args)
            .output()
            .expect("git runs");
        assert!(
            output.status.success(),
            "git {args:?} in {} failed: {}",
            dir.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }
}
