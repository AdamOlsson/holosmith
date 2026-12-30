//! Routes and the one servable app: the seam attaches its guards to (ADR-0007).
//!
//! Feature code adds routes to [`Routes`]. The only value that can be served is [`App`], and
//! `Router::layer` runs in exactly one place — [`App::new`] — because a layer applied at the
//! call site would wrap only the routes that existed when it ran, and a route added later
//! would silently skip it. That single layer is also what makes the guards unavoidable: a
//! route registered by any later story passes through them without knowing they exist.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::{BytesRejection, PathRejection};
use axum::extract::ws::{WebSocketUpgrade, rejection::WebSocketUpgradeRejection};
use axum::extract::{Extension, Path, RawQuery, Request};
use axum::handler::Handler;
use axum::http::{HeaderMap, Method, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodRouter, get};

use crate::backend::Backends;
use crate::config::Config;
use crate::drain::{Control, Drain};
use crate::git::deleter::Deleter;
use crate::git::merge::Merges;
use crate::http::changes;
use crate::http::dictation;
use crate::http::error::ApiError;
use crate::http::guard::{self, Guards};
use crate::http::health::{self, Health};
use crate::http::merge;
use crate::http::projects;
use crate::http::publish;
use crate::http::retrospect;
use crate::http::sessions;
use crate::http::streams;
use crate::http::terminal;
use crate::http::update;
use crate::http::update_repair;
use crate::runtime::Runtime;
use crate::session_host::provisioner::Provisioner;
use crate::session_host::reconcile::Reconciler;
use crate::session_host::stop::Stopper;
use crate::session_host::sweeper::Sweeper;
use crate::state::db::Database;
use crate::state::events::{EventWriter, StreamRegistry};
use crate::state::recording::Recording;
use crate::state::sessions::state::Transitioner;
use crate::web;

/// What a handler may read: the config in force, this run's backend and start time, the one open
/// database, the event writer's handle, the sessions with a stream open, and the backend that
/// performs provisioning and the lifecycle.
///
/// The database is reached through the `Arc<Mutex<Database>>` ADR-0012 introduced; ADR-0013 keeps
/// it and adds the writer thread on top: the guard is held only across synchronous repository
/// calls and never across an `.await`, and the writer takes it for its own transaction only. The
/// writer handle is a sender, so cloning the state clones a queue, not the writer. The stream
/// registry is one `Arc`, cloned with the state per request (ADR-0014). `backend` is the value a
/// spawned provisioner takes with it; `runtime.backend` is only which one this run chose
/// (ADR-0015).
#[derive(Debug, Clone)]
pub struct AppState {
    pub config: Config,
    pub runtime: Runtime,
    pub database: Arc<Mutex<Database>>,
    pub events: EventWriter,
    /// The recorded terminal output: the handle a replay reads pages through, and the value the backends' producers
    /// record into (ADR-0140).
    ///
    /// The state's rather than the backend's alone because two readers reach it: the producer is the backend's
    /// terminal reader, and the consumer is a pane's replay, which is a route. One value, so the seq a pane streams
    /// and the seq it reads back are the same sequence.
    pub recording: Recording,
    /// Which sessions have an SSE stream open: closes them, reads the count.
    pub streams: StreamRegistry,
    /// Which sessions have a terminal pane attached: the same registry, one value per kind of connection.
    ///
    /// A pane's connection is the browser's and the session's is not (ADR-0138), so the count is what the idle
    /// stop's quiet rule reads (ADR-0135 D5, ADR-0141) — a session somebody is reading is never swept — and what a
    /// delete would close if it ever needed to. The registry is the grid's one input as well: a pane reports the grid
    /// it is showing and the registry answers the smallest of them, which every attached pane then writes (ADR-0135
    /// D3, ADR-0139). A reload stays legal because both are released: a closed pane gives its count and its grid
    /// back, and the session is untouched.
    pub panes: StreamRegistry,
    pub backend: Backends,
    /// Dictation's process-wide state: config projection, the service client, timeouts and the one hold per process.
    pub dictation: crate::dictation::Dictation,
    /// Whether this process is draining for a restart. Not the database's: the state is the
    /// process's, and a row would outlive the restart the drain exists to precede and lie about it. Every
    /// clone of this state carries the same bit, which is what lets a handler read it on the request path
    /// while the socket's own task sets it.
    pub drain: Control,
    /// One merge per project at a time (spec item 12's rule 2). Here rather than in a handler for the
    /// reason the state's other handles are: two requests must share the lock, so it must be the state's, and a
    /// clone of the state clones the `Arc` rather than the map.
    pub merges: Merges,
    /// The external programs this *request path* runs, as opposed to the ones a startup check runs.
    ///
    /// Only `df` today, for the floor: a create and a resume measure the data root's free space before
    /// they start anything, with the same reader the boot and `doctor` use ([`crate::disk`]). The field is the
    /// state's for the reason [`Tools`](crate::preflight::Tools) is a parameter at all — this crate denies
    /// `unsafe`, so a test cannot `set_var` a `PATH`, and a shim it wrote is the only way to put a machine's
    /// answer under a test's control. The production value is the program's name, which `PATH` resolves.
    pub tools: crate::preflight::Tools,
    /// The Retrospective: one in-memory run state, the report list and the broker adapter a run uses.
    pub retrospect: crate::retrospect::Retrospective,
    /// The Update sheet's state: the report and log under `<data_root>/update` (read across the restart the
    /// update performs) and the broker adapter that launches the fixed updater container.
    pub update: crate::update::Update,
}

impl AppState {
    /// A provisioner wired to this state's backend, database and event writer.
    ///
    /// Here rather than in the handler so the three handles a background task needs are cloned in
    /// one place: a second wiring would be a second thing to keep right.
    pub fn provisioner(&self) -> Provisioner {
        Provisioner::new(
            self.backend.clone(),
            Arc::clone(&self.database),
            self.events.clone(),
        )
    }

    /// The one state function, wired to this state's database and event writer.
    ///
    /// Here for the same reason as [`Self::provisioner`]: a story that changes a session's state
    /// reaches it through the state it already has, so the two handles cannot be wired wrong or
    /// half-wired.
    pub fn transitioner(&self) -> Transitioner {
        Transitioner::new(Arc::clone(&self.database), self.events.clone())
    }

    /// The delete flow's removal task, wired to this state's backend, database and stream registry
    ///
    ///
    /// Here for the same reason as the three above: the delete handler clones the three handles a
    /// background removal needs in one place. The registry is the state's own, so a session's open
    /// streams are the ones it closes.
    pub fn deleter(&self) -> Deleter {
        Deleter::new(
            self.backend.clone(),
            Arc::clone(&self.database),
            self.streams.clone(),
            self.config.secrets_path(),
            self.config.data_root.clone(),
        )
    }

    /// The one way a session's container is stopped, wired to this state's backend and database
    ///
    ///
    /// Its users — the sweeper, the create's eviction, the disk cap and the delete — all need the same two
    /// handles, and spec item 6's flag has to be written before the call in all of them (ADR-0038). A
    /// helper here is what keeps that order in one place.
    pub fn stopper(&self) -> Stopper {
        Stopper::new(self.backend.clone(), Arc::clone(&self.database))
    }

    /// The idle stop's sweeper, wired to this state's backend, database, event writer, pane registry and
    /// recording.
    ///
    /// `None` when `idle_stop_min` is 0, which is the key's off switch: an operator who wants no idle
    /// stop should not have to pay for a task that sweeps and finds nothing. The decision lives here
    /// rather than in `serve` so there is one place that reads the key (ADR-0025).
    ///
    /// `panes` and `recording` are the two halves of "quiet": who is attached, and when the terminal last
    /// produced a byte (ADR-0141). They are this state's own values, so the registry a create and a pane report
    /// through is the registry the sweep reads.
    ///
    /// Here for the same reason as the four above: the handles a background policy needs are cloned in
    /// one place.
    pub fn sweeper(&self) -> Option<Sweeper> {
        let idle_min = self.config.idle_stop_min;
        if idle_min == 0 {
            return None;
        }
        Some(Sweeper::new(
            self.stopper(),
            Arc::clone(&self.database),
            self.events.clone(),
            // `clock::minutes`, not `* 60`: the key is a `u64` the config layer accepts without a
            // ceiling, and a wrapped bound would turn "stop after a week" into "stop immediately".
            crate::clock::minutes(idle_min),
            self.panes.clone(),
            self.recording.clone(),
        ))
    }

    /// The per-session disk soft cap's watchdog, wired to this state's stopper, rows, writer, the `du` this run
    /// measures worktrees with, the broker client for inner Docker storage and the cap itself (spec item 14,
    /// ADR-0205).
    ///
    /// `None` when `session_disk_soft_gb` is 0, which is the key's off switch: an operator who wants no cap
    /// should not pay for a task that measures nothing (the sweeper's rule, ADR-0025). The decision lives here
    /// rather than in `serve` so there is one place that reads the key — and so a `0` never reaches
    /// [`crate::session_host::quota::over`], whose comparison against a zero cap would answer "over" for any worktree at all.
    ///
    /// Here for the same reason as the six above: the handles a background policy needs are cloned in one place.
    pub fn quota(&self) -> Option<crate::session_host::quota::Quota> {
        let limit_gb = self.config.session_disk_soft_gb;
        if limit_gb == 0 {
            return None;
        }
        Some(crate::session_host::quota::Quota::new(
            self.stopper(),
            Arc::clone(&self.database),
            self.events.clone(),
            crate::session_host::quota::WorktreeUsage::new(self.tools.du.clone()),
            self.backend.broker_client(),
            limit_gb,
        ))
    }

    /// The stopped-session expiry's daily job, wired to this state (spec item 15).
    ///
    /// **Always present, unlike [`Self::sweeper`] and [`Self::quota`]** — there is no off switch, and the absence
    /// is a decision rather than an omission: `stopped_ttl_days` already refuses `0` (`config/mod.rs`), and a `0`
    /// here would mean "remove every stopped session the moment it stops", not "never". An operator who wants no
    /// expiry raises the number. A `None` arm would be a second spelling of an answer the config already
    /// gives.
    ///
    /// It takes the state itself rather than four handles, because it calls the delete flow's own second half
    /// ([`crate::http::sessions::complete_deletion`]) and a second wiring of backend, transitioner, deleter and
    /// `[merge] targets` would be exactly the drift that rule exists to prevent.
    ///
    /// Here for the same reason as the eight above: the handles a background policy needs are cloned in one
    /// place, so a test drives the wiring `serve` uses rather than a second one.
    pub fn expiry(&self) -> crate::session_host::expiry::Expiry {
        crate::session_host::expiry::Expiry::new(self.clone(), self.config.stopped_ttl_days)
    }

    /// The startup reconcile, wired to this state's rows, backend, writer, config and this run's backend
    ///
    ///
    /// Here for the same reason as the six above, and with one extra job: the *runtime* backend decides
    /// whether the name half runs at all (containers and networks exist only in a Docker run), so the two
    /// words `serve` resolved — the config's and this run's — cannot be mixed up by a caller.
    pub fn reconciler(&self) -> Reconciler {
        Reconciler::new(
            Arc::clone(&self.database),
            self.events.clone(),
            self.backend.clone(),
            &self.config,
            self.runtime.backend,
        )
    }

    /// The drain's sequence, wired to this state's flag, rows, stopper and event writer.
    ///
    /// Here for the same reason as the seven above, and with one extra job: the flag is *this* state's, so a
    /// drain built anywhere else would set a bit no handler reads. `None` of the four handles could be wired
    /// wrong without the type saying so, which is the whole argument for the helpers.
    pub fn drainer(&self) -> Drain {
        Drain::new(
            self.drain.clone(),
            Arc::clone(&self.database),
            self.stopper(),
            self.events.clone(),
        )
    }
}

/// Whether a route may change state. Recorded at registration, because item 4's "`GET`
/// endpoints are read-only" is not something a test can observe from outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteKind {
    ReadOnly,
    Mutating,
}

/// A registered route, as the app holds it for inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestEntry {
    pub path: String,
    pub method: Method,
    pub kind: RouteKind,
}

/// A route table. There is no constructor from a bare `Router` and no accessor that returns
/// one, so a route can only exist inside the app that carries the layer.
pub struct Routes {
    router: Router<()>,
    manifest: Vec<ManifestEntry>,
}

impl Routes {
    /// An empty table. Feature code builds one and hands it to [`App::new`].
    pub fn new() -> Self {
        Self {
            router: Router::new(),
            manifest: Vec::new(),
        }
    }

    /// A read-only route answered by `GET`.
    pub fn get<H, T>(self, path: &str, handler: H) -> Self
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        self.register(path, Method::GET, RouteKind::ReadOnly, get(handler))
    }

    /// A read-only route answered by `HEAD`.
    pub fn head<H, T>(self, path: &str, handler: H) -> Self
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        self.register(
            path,
            Method::HEAD,
            RouteKind::ReadOnly,
            axum::routing::head(handler),
        )
    }

    /// A mutating route answered by `POST`.
    pub fn post<H, T>(self, path: &str, handler: H) -> Self
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        self.register(
            path,
            Method::POST,
            RouteKind::Mutating,
            axum::routing::post(handler),
        )
    }

    /// A mutating route answered by `PUT`.
    pub fn put<H, T>(self, path: &str, handler: H) -> Self
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        self.register(
            path,
            Method::PUT,
            RouteKind::Mutating,
            axum::routing::put(handler),
        )
    }

    /// A mutating route answered by `PATCH`.
    pub fn patch<H, T>(self, path: &str, handler: H) -> Self
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        self.register(
            path,
            Method::PATCH,
            RouteKind::Mutating,
            axum::routing::patch(handler),
        )
    }

    /// A mutating route answered by `DELETE`.
    pub fn delete<H, T>(self, path: &str, handler: H) -> Self
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        self.register(
            path,
            Method::DELETE,
            RouteKind::Mutating,
            axum::routing::delete(handler),
        )
    }

    /// Set the handler for every request no route matches.
    ///
    /// The manifest records nothing for it: it answers every method, and its body only reads
    /// (an asset, the app shell, the not-found envelope), so a mutating fallback is not
    /// expressible through this API.
    pub fn fallback<H, T>(self, handler: H) -> Self
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        Self {
            router: self.router.fallback(handler),
            manifest: self.manifest,
        }
    }

    /// Add one method to one path and record what it is. Each helper above takes a handler
    /// rather than a `MethodRouter`, which is what makes a `Mutating` kind on a `GET`
    /// unexpressible; axum merges the method routers of a path, so later methods merge too.
    /// The kind is what each helper declares, never what the method implies: deriving it would
    /// make the manifest test a tautology (ADR-0010).
    fn register(
        self,
        path: &str,
        method: Method,
        kind: RouteKind,
        methods: MethodRouter<()>,
    ) -> Self {
        let Self {
            router,
            mut manifest,
        } = self;
        manifest.push(ManifestEntry {
            path: path.to_string(),
            method,
            kind,
        });
        Self {
            router: router.route(path, methods),
            manifest,
        }
    }
}

impl Default for Routes {
    fn default() -> Self {
        Self::new()
    }
}

/// The only servable value.
pub struct App {
    router: Router<()>,
    requests: RequestCounter,
    manifest: Vec<ManifestEntry>,
}

impl App {
    /// Wrap the route table in the layer every request passes through, fallback included.
    ///
    /// The layer is the one `Router::layer` call in the crate (ADR-0007), so the guards and the
    /// counter cannot be assembled in a different order anywhere else.
    pub fn new(routes: Routes, guards: Guards) -> Self {
        let Routes { router, manifest } = routes;
        let requests = RequestCounter::new();
        let counter = Arc::clone(&requests.0);
        // Cloned per request, so the guards are shared rather than rebuilt: the allow-list is
        // resolved once, at startup.
        let guards = Arc::new(guards);
        Self {
            router: router.layer(middleware::from_fn(move |request, next| {
                let counter = Arc::clone(&counter);
                let guards = Arc::clone(&guards);
                async move { edge(counter, guards, request, next).await }
            })),
            requests,
            manifest,
        }
    }

    /// This app's request counter, so a test can prove the layer ran on a given path. Hidden
    /// from the docs on purpose: observation is not part of the seam extends.
    #[doc(hidden)]
    pub fn counter(&self) -> RequestCounter {
        self.requests.clone()
    }

    /// The routes this app carries and whether each may change state. Hidden from the docs for
    /// the same reason as [`Self::counter`]: evidence for a test, not part of the seam.
    #[doc(hidden)]
    pub fn manifest(&self) -> &[ManifestEntry] {
        &self.manifest
    }

    /// The router `axum::serve` takes. Crate-private on purpose: [`crate::serve::run`] is the
    /// only caller, so nothing outside this crate can serve a router that skipped [`App::new`].
    pub(crate) fn into_router(self) -> Router<()> {
        self.router
    }
}

/// How many requests one [`App`] has answered.
#[derive(Debug, Clone)]
pub struct RequestCounter(Arc<AtomicU64>);

impl RequestCounter {
    fn new() -> Self {
        Self(Arc::new(AtomicU64::new(0)))
    }

    /// Requests answered since the app was built.
    pub fn served(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

/// The control listener's route table: the health endpoint, the sessions collection (its list, its
/// create and one row), the session's event stream and its terminal pane, a session's resume and delete, the
/// projects collection, the embedded app, and the two answers to an unknown path (ADR-0007).
pub fn router(state: AppState) -> Routes {
    let state = Arc::new(state);
    let health_state = Arc::clone(&state);
    let list_state = Arc::clone(&state);
    let one_state = Arc::clone(&state);
    let create_state = Arc::clone(&state);
    let stream_state = Arc::clone(&state);
    let changes_state = Arc::clone(&state);
    let changes_diff_state = Arc::clone(&state);
    let commits_state = Arc::clone(&state);
    let merge_state = Arc::clone(&state);
    let publish_state = Arc::clone(&state);
    let resume_state = Arc::clone(&state);
    let device_notice_state = Arc::clone(&state);
    let delete_state = Arc::clone(&state);
    let projects_list_state = Arc::clone(&state);
    let project_create_state = Arc::clone(&state);
    let terminal_state = Arc::clone(&state);
    let dictation_status_state = Arc::clone(&state);
    let dictation_stream_state = Arc::clone(&state);
    let retrospect_status_state = Arc::clone(&state);
    let retrospect_trigger_state = Arc::clone(&state);
    let retrospect_report_state = Arc::clone(&state);
    let update_report_state = Arc::clone(&state);
    let update_trigger_state = Arc::clone(&state);
    let update_repair_state = Arc::clone(&state);
    let update_log_state = Arc::clone(&state);
    let routes = Routes::new()
        .get("/api/health", move || {
            let state = Arc::clone(&health_state);
            async move { health::respond(&Health::of(&state.config, &state.runtime, &state.drain)) }
        })
        // Read-only, so the guards apply as they do to every other `GET`, the manifest records
        // `ReadOnly`, and nothing new is needed for the list (ADR-0017).
        .get("/api/sessions", move || {
            let state = Arc::clone(&list_state);
            async move { sessions::list(&state).await }
        })
        // One row, for the session screen's first answer. Read-only like the list, and
        // `not_found` for an id the table does not hold.
        //
        // The path is taken as a `Result`, for the same reason the create takes its body as one:
        // a `%FF` segment is not valid UTF-8, and a rejection left to axum answers `text/plain`
        // 400 outside ADR-0008's envelope. A segment that is not a name we could look up is a
        // name the table does not hold, so the answer is the envelope's `not_found`.
        .get(
            "/api/sessions/{id}",
            move |id: Result<Path<String>, PathRejection>| {
                let state = Arc::clone(&one_state);
                let id = id.map(|Path(id)| id).unwrap_or_default();
                async move { sessions::one(&state, &id).await }
            },
        )
        // The body is taken as a `Result`, not as `Bytes`: a rejection left to axum answers a
        // `text/plain` 400/413 outside ADR-0008's envelope, so the handler maps it to `bad_body`
        // itself (ADR-0012).
        .post(
            "/api/sessions",
            move |headers: HeaderMap, body: Result<Bytes, BytesRejection>| {
                let state = Arc::clone(&create_state);
                async move { sessions::create(&state, headers, body).await }
            },
        )
        // Read-only, so the guards apply as they do to every other `GET` and the manifest says
        // which kind it is (D7). `{id}` is axum 0.8's capture syntax; the spec writes `:id`.
        //
        // The path is a `Result` here too: the route answers the envelope for a segment that
        // is not UTF-8, and a second route on the same prefix that answered `text/plain` would be
        // one rule with two spellings.
        .get(
            "/api/sessions/{id}/events",
            move |id: Result<Path<String>, PathRejection>, headers: HeaderMap| {
                let state = Arc::clone(&stream_state);
                let id = id.map(|Path(id)| id).unwrap_or_default();
                async move { streams::respond(&state, &id, &headers).await }
            },
        )
        // One pane's connection to the session's terminal: the terminal's channel, and the first route in this
        // table that is a WebSocket (ADR-0138). A handshake is a `GET`, so it can only be registered here, and the
        // manifest's `ReadOnly` therefore means what the manifest has always meant — no state-changing *HTTP*
        // method. What travels after the upgrade is not nothing: the pane writes into the pty. Two things stand
        // where a mutating route's three headers stand, and neither is a header the browser can refuse to send. The
        // request asks `Guards::origin_accepted` itself, because a WebSocket is not protected by CORS and because
        // `Guards::check`'s two extra headers are for methods a browser's handshake cannot use; and the write is
        // bounded by the pane's own message size.
        //
        // Both extractors are taken as `Result`s for the reason the neighbours take theirs: the path, because a
        // `%FF` segment is a session the table does not hold, and the upgrade, whose own rejection is axum's
        // `text/plain` 400 and has no business being the one plain-text answer under this prefix. The query is
        // `RawQuery`, whose rejection is `Infallible`, and it is the handler's to read: `?since=<seq>` is the pane's
        // resume point and a spelling it cannot read is refused there (ADR-0180).
        .get(
            "/api/sessions/{id}/terminal",
            move |id: Result<Path<String>, PathRejection>,
                  query: RawQuery,
                  headers: HeaderMap,
                  guards: Option<Extension<Arc<Guards>>>,
                  upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>| {
                let state = Arc::clone(&terminal_state);
                let id = id.map(|Path(id)| id).unwrap_or_default();
                async move {
                    let Ok(upgrade) = upgrade else {
                        return ApiError::bad_handshake().into_response();
                    };
                    // The layer put them on the request (see `edge`), so this is the same value it checked with
                    // rather than a second reading of the config. Absent is a route reached without the layer,
                    // which cannot happen and is answered as a server fault rather than a plain-text extraction
                    // failure.
                    let Some(Extension(guards)) = guards else {
                        return ApiError::internal().into_response();
                    };
                    terminal::respond(&state, &guards, &id, query, &headers, upgrade).await
                }
            },
        )
        // The changes view's summary: what a session changed and whether it can merge. Read-only on the
        // same terms as its neighbours — the manifest records it `ReadOnly` and every guard applies — and it is
        // the one session route whose work is host git in the project repository rather than the database or the
        // backend. The path is a `Result` for the same reason as its siblings: a `%FF` segment is a session the
        // table does not hold.
        .get(
            "/api/sessions/{id}/changes",
            move |id: Result<Path<String>, PathRejection>| {
                let state = Arc::clone(&changes_state);
                let id = id.map(|Path(id)| id).unwrap_or_default();
                async move { changes::respond(&state, &id).await }
            },
        )
        // The two commit counts the delete sheet's second dialog reads — `{"ahead":n,"unmerged":n}` — answered
        // from one repository read: a `rev-parse --verify --quiet` for the branch, one `rev-list --count` for
        // `ahead`, then a `rev-parse` plus a `rev-list --count` per existing `main`/`master`, and no refusal for
        // any way the question cannot be asked. Read-only like its neighbours, and deliberately **not** `…/changes`
        // — that route is `merge-tree`, the diff and the file list, and every one of those can fail for a reason
        // that has nothing to do with deleting.
        .get(
            "/api/sessions/{id}/commits",
            move |id: Result<Path<String>, PathRejection>| {
                let state = Arc::clone(&commits_state);
                let id = id.map(|Path(id)| id).unwrap_or_default();
                async move { sessions::commits(&state, &id).await }
            },
        )
        // The unified diff: spec item 12's second bullet, `…/changes`'s read with a `path` to narrow it.
        // Read-only on the same terms as its neighbours — a `GET`, so the manifest records `ReadOnly` and every
        // guard applies — and host git in the project repository like the summary beside it. The query is taken
        // as `RawQuery`, whose rejection is `Infallible`: `path` is optional (no `path` is the whole branch) and
        // what it means is the handler's to read, refuse and answer. The path is a `Result` for the same reason
        // as its siblings: a `%FF` segment is a session the table does not hold.
        .get(
            "/api/sessions/{id}/changes/diff",
            move |id: Result<Path<String>, PathRejection>, query: RawQuery| {
                let state = Arc::clone(&changes_diff_state);
                let id = id.map(|Path(id)| id).unwrap_or_default();
                async move { changes::respond_diff(&state, &id, query).await }
            },
        )
        // The merge: spec item 12's rules 2 and 4, and the first route in this build whose work writes
        // to the project repository. Mutating, so every guard applies and the manifest records it; `routes.post`
        // is what makes a `ReadOnly` kind unexpressible. Host git like the changes view beside it — no container
        // is asked anything — and the one route here that takes a lock the state owns, because two merges into
        // one project must not interleave. The path and the body are `Result`s for the reason every route's are.
        .post(
            "/api/sessions/{id}/merge",
            move |id: Result<Path<String>, PathRejection>, body: Result<Bytes, BytesRejection>| {
                let state = Arc::clone(&merge_state);
                let id = id.map(|Path(id)| id).unwrap_or_default();
                async move { merge::respond(&state, &id, body).await }
            },
        )
        // The publish: item 12's last route, and the first in this build whose work reaches **out** of
        // the machine. Mutating, so every guard applies and a `ReadOnly` kind is unexpressible; host git like the
        // merge beside it — the push is the server user's own git, and no container is asked anything — and the
        // path and the body are `Result`s for the reason its neighbours' are. The manifest's kind is what keeps a
        // route that writes somebody else's repository behind ADR-0010's three headers.
        .post(
            "/api/sessions/{id}/publish",
            move |id: Result<Path<String>, PathRejection>, body: Result<Bytes, BytesRejection>| {
                let state = Arc::clone(&publish_state);
                let id = id.map(|Path(id)| id).unwrap_or_default();
                async move { publish::respond(&state, &id, body).await }
            },
        )
        // The resume: a mutating route with no body. The path is a `Result` for the same
        // reason as its siblings — a `%FF` segment is a session the table does not hold.
        .post(
            "/api/sessions/{id}/resume",
            move |id: Result<Path<String>, PathRejection>| {
                let state = Arc::clone(&resume_state);
                let id = id.map(|Path(id)| id).unwrap_or_default();
                async move { sessions::resume(&state, &id).await }
            },
        )
        // The device notice's acknowledgement: a mutating route with no body. The path is a `Result` for the
        // same reason as its siblings — a `%FF` segment is a session the table does not hold.
        .post(
            "/api/sessions/{id}/device-notice/ack",
            move |id: Result<Path<String>, PathRejection>| {
                let state = Arc::clone(&device_notice_state);
                let id = id.map(|Path(id)| id).unwrap_or_default();
                async move { sessions::ack_device_notice(&state, &id).await }
            },
        )
        // The delete: the one route in this table whose method is not `GET` or `POST`, and
        // `Routes::delete` already records it `Mutating`, so the guards apply as they do to a
        // resume. It takes nothing but the path: a delete is never refused, so it has no query to read.
        .delete(
            "/api/sessions/{id}",
            move |id: Result<Path<String>, PathRejection>| {
                let state = Arc::clone(&delete_state);
                let id = id.map(|Path(id)| id).unwrap_or_default();
                async move { sessions::delete(&state, &id).await }
            },
        )
        // The **projects collection**: the names the new-session sheet offers, and the press that makes one.
        // The list is `ReadOnly` — it reads the projects root and answers it — and the create is `Mutating` like the
        // session create beside it, so every guard applies to it. Both go through `worktree::projects` and
        // `projectfile::create`, the same two values `holosmith project list` and the file's two writers use, so the
        // form and the command cannot disagree about which names exist. Neither has a body worth a path parameter.
        .get("/api/projects", move || {
            let state = Arc::clone(&projects_list_state);
            async move { projects::list(&state).await }
        })
        .post(
            "/api/projects",
            move |body: Result<Bytes, BytesRejection>| {
                let state = Arc::clone(&project_create_state);
                async move { projects::create(&state, body).await }
            },
        )
        // The Retrospective: status is a read, the trigger mutates (so every guard applies), and one current
        // report's markdown is read at its own address. The report path is a `Result` for the neighbours'
        // reason: a non-UTF-8 segment is not a current report and must answer the 404 envelope.
        .get("/api/retrospect", move || {
            let state = Arc::clone(&retrospect_status_state);
            async move { retrospect::status_route(&state) }
        })
        .post("/api/retrospect", move || {
            let state = Arc::clone(&retrospect_trigger_state);
            async move { retrospect::trigger_route(&state).await }
        })
        .get(
            "/api/retrospect/reports/{stamp}",
            move |stamp: Result<Path<String>, PathRejection>| {
                let state = Arc::clone(&retrospect_report_state);
                let stamp = stamp.map(|Path(stamp)| stamp).unwrap_or_default();
                async move { retrospect::report_route(&state, &stamp) }
            },
        )
        // The Update sheet's four routes: the report is a read, the trigger and the repair mutate (so every
        // guard applies), and the log is a read of the bounded tail. There is no `/api/update/candidate` route.
        .get("/api/update", move || {
            let state = Arc::clone(&update_report_state);
            async move { update::report_route(&state).await }
        })
        .post("/api/update", move || {
            let state = Arc::clone(&update_trigger_state);
            async move { update::trigger_route(&state).await }
        })
        .post(
            "/api/update/repair",
            move |headers: HeaderMap, body: Result<Bytes, BytesRejection>| {
                let state = Arc::clone(&update_repair_state);
                async move { update_repair::repair(&state, headers, body).await }
            },
        )
        .get("/api/update/log", move || {
            let state = Arc::clone(&update_log_state);
            async move { update::log_route(&state) }
        })
        // Dictation's status probe and stream handshake: both are `GET`, so the manifest records `ReadOnly`,
        // the edge layer checks Host and owner, and the handshake checks Origin itself as the terminal pane does.
        .get("/api/dictation", move || {
            let state = Arc::clone(&dictation_status_state);
            async move { dictation::status_route(&state).await }
        })
        .get(
            "/api/dictation/stream",
            move |headers: HeaderMap,
                  guards: Option<Extension<Arc<Guards>>>,
                  upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>| {
                let state = Arc::clone(&dictation_stream_state);
                async move {
                    let Some(Extension(guards)) = guards else {
                        return ApiError::internal().into_response();
                    };
                    dictation::stream_route(&state, &guards, &headers, upgrade).await
                }
            },
        );

    routes.fallback(fallback)
}

/// The `edge` layer: request accounting, the guards, and one `debug` line, in that order.
///
/// A rejected request is counted like any other, which is why the counter runs first. The CORS
/// strip runs on both answers — a refusal and a route's response — because "no CORS header,
/// ever" is unconditional (ADR-0010).
async fn edge(
    counter: Arc<AtomicU64>,
    guards: Arc<Guards>,
    mut request: Request,
    next: Next,
) -> Response {
    let served = counter.fetch_add(1, Ordering::Relaxed) + 1;
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    // The resolved checks travel with the request, so a route that has to ask one itself — the terminal's handshake,
    // which is a `GET` and so outside `check`'s mutating-route headers (ADR-0138) — asks the value this layer already
    // decided with rather than a second reading of the config. Inserted before the checks run, so the value is on the
    // request whichever answer this layer gives: a handler only ever sees a request this layer admitted.
    request.extensions_mut().insert(Arc::clone(&guards));
    let mut response = if is_guard_exempt(&method, &path) {
        next.run(request).await
    } else {
        match guards.check(&request) {
            Some(error) => error.into_response(),
            None => next.run(request).await,
        }
    };
    guard::strip_cors(&mut response);
    tracing::debug!(
        target: "holosmith::http",
        served,
        %method,
        path = %path,
        status = response.status().as_u16(),
        "request"
    );
    response
}

/// The only request no guard applies to: the health endpoint, on `GET` or `HEAD`.
///
///  reads this predicate instead of inventing its own list. `HEAD` is included because
/// axum answers it from the `GET` route, so exempting one and not the other would break the
/// header probe the operator and `systemd` use.
pub fn is_guard_exempt(method: &Method, path: &str) -> bool {
    path == "/api/health" && (*method == Method::GET || *method == Method::HEAD)
}

/// Everything no route matched.
///
/// A file the app ships is served as itself; anything else a browser asks for outside `/api/`
/// is the app shell, so `/sessions/7` survives a reload without the server knowing about it.
/// Under `/api/`, and for methods that are not `GET` or `HEAD`, the answer is ADR-0008's
/// envelope: no HTML error pages.
async fn fallback(method: Method, uri: Uri) -> Response {
    let path = uri.path();
    if method != Method::GET && method != Method::HEAD {
        return ApiError::not_found().into_response();
    }
    if let Some((bytes, content_type)) = web::asset(path) {
        return (
            [
                (header::CONTENT_TYPE, content_type),
                // Asked only about a file the app carries: an `/assets/` path it does not carry falls through to the
                // shell below, and the shell is never immutable whatever the address looked like.
                (header::CACHE_CONTROL, cache_control(path)),
            ],
            bytes,
        )
            .into_response();
    }
    if path.starts_with("/api/") {
        return ApiError::not_found().into_response();
    }
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, REVALIDATE),
        ],
        web::index_html(),
    )
        .into_response()
}

/// A file Vite put a content hash in the name of: a year, and no revalidation for it.
const IMMUTABLE: &str = "public, max-age=31536000, immutable";

/// A file whose name says nothing about its bytes, so a browser has to ask again before it uses its copy.
const REVALIDATE: &str = "no-cache";

/// What a browser may keep of one file the app ships (ADR-0181).
///
/// `/assets/` is Vite's output directory and every name in it carries the hash of its own bytes, so a year and
/// `immutable` is a truthful answer: a changed file is a different name. Everything else is unhashed — the shell, the
/// worker, the manifest, the icons, the fonts — and is revalidated on every load. That is the whole of what a press
/// that stays in the page buys: the bundle is not downloaded again on the way back, and the shell that arrives is the
/// one this binary carries, and the worker is a file a deploy can move (ADR-0163).
fn cache_control(path: &str) -> &'static str {
    if path.starts_with("/assets/") {
        IMMUTABLE
    } else {
        REVALIDATE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_health_endpoint_is_exempt_on_get_and_head_only() {
        assert!(is_guard_exempt(&Method::GET, "/api/health"));
        assert!(is_guard_exempt(&Method::HEAD, "/api/health"));
        for method in [Method::POST, Method::PUT, Method::DELETE, Method::OPTIONS] {
            assert!(
                !is_guard_exempt(&method, "/api/health"),
                "{method} on the health endpoint must still be checked"
            );
        }
    }

    #[test]
    fn nothing_else_is_exempt() {
        for path in [
            "/",
            "/api/",
            "/api/health/",
            "/api/healthz",
            "/api/sessions",
            "/index.html",
        ] {
            assert!(
                !is_guard_exempt(&Method::GET, path),
                "{path} must not be exempt"
            );
        }
    }

    #[test]
    fn a_fingerprinted_asset_is_immutable_and_everything_else_is_revalidated() {
        // Vite's `/assets/` names carry the hash of the bytes they are, so the answer is true for a year; the shell and
        // the worker are unhashed files a deploy replaces in place, so a browser has to ask again (ADR-0181).
        assert_eq!(cache_control("/assets/index-C78v6bLQ.js"), IMMUTABLE);
        assert_eq!(cache_control("/assets/index-BKmtYl64.css"), IMMUTABLE);
        for path in [
            "/index.html",
            "/sw.js",
            "/manifest.webmanifest",
            "/icons/icon-192.png",
            "/fonts/Manrope-600.woff2",
            "/logo.png",
        ] {
            assert_eq!(cache_control(path), REVALIDATE, "{path}");
        }
    }

    #[test]
    fn a_route_table_takes_routes_and_a_fallback() {
        // Only the compile is asserted here: `Routes` has no constructor from a `Router` and
        // no accessor returning one, which is the rule the type exists for. The behaviour of
        // the table and of the layer is `tests/http_contract.rs`.
        let routes = Routes::new()
            .get("/api/health", || async { "ok" })
            .fallback(|| async { "fallback" });
        let app = App::new(routes, Guards::from_config(&Config::default()));
        assert_eq!(app.counter().served(), 0);
    }
}
