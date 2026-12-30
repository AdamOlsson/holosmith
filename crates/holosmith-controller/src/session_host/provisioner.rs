//! The provisioner: the background work that turns an accepted session into a running one,
//! reporting progress by step.
//!
//! `POST /api/sessions` writes the row and answers 202; this is what happens next, off the
//! request's task, so a slow start never looks like a failed tap (spec item 7). It runs the four
//! steps in order, emits one `session.status` event as each begins, and ends the session in
//! `idle` — or, on a failure, undoes the steps that completed and ends it in `error` with a
//! reason.
//!
//! Three rules it keeps, each with a story behind it:
//!
//! - **The row moves first, the event follows.** An event is a claim about durable state, so the
//!   write happens before the announcement; a client that acts on `idle` finds a row that says
//!   `idle`. The step events claim nothing about the row, so they are emitted before the step
//!   runs — that is what makes a slow start legible *while* it is slow.
//! - **No lock is held across an `.await`.** Every status write is one synchronous block through
//!   `Arc<Mutex<Database>>` (ADR-0012/ADR-0013); the guard is not `Send`, so the compiler
//!   enforces it, and the event writer's commit can never wait on this task.
//! - **This is not a state machine.** a later change owns the table and the one function that writes a
//!   state. The provisioner asks it for `starting → idle` (`PiReady`) or `starting → error`
//!   (`ProvisioningFailed`) and emits the four step reports itself, because a step beginning is
//!   not a state change: its payload says `from: starting, to: starting, step: …`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tokio::task::JoinHandle;

use crate::backend::{Backends, ProcessEnd, Provisioned, SessionBackend, Step, StepNotes};
use crate::clock;
use crate::exit::Exits;
use crate::images::Fetch;
use crate::progress::Progress;
use crate::state::db::Database;
use crate::state::events::{EventWriter, NewEvent};
use crate::state::sessions::state::{SESSION_STATUS, SessionStatus, Transitioner, Trigger};
use crate::state::sessions::{Session, Status};

/// The provisioner's handles: where to run steps, where the row is, and where events go.
///
/// `Clone` because the create handler builds one per accepted session and hands it to a task; the
/// four fields are a backend value, one `Arc`, a sender and a cheap handle, so cloning copies no state.
#[derive(Debug, Clone)]
pub struct Provisioner {
    backend: Backends,
    database: Arc<Mutex<Database>>,
    events: EventWriter,
    /// What a finished agent process's exit means, once the pi step has left one running.
    ///
    /// Built here from the row database rather than passed in: the data root is the directory the database
    /// lives in ([`Exits::for_database`]), so the two handles this runner already has are all an exit's
    /// consequences need.
    exits: Exits,
    /// What the success ending records when the run is a **recovery** rather than a request.
    ///
    /// `None` — every provisioner a create or a resume builds — settles to a bare `idle`. A startup
    /// recovery of a row that was `running` settles to `idle` **with** `interrupted`, so the reason survives
    /// the re-provision and the row the operator comes back to says what happened to the turn. The failure
    /// ending ignores it: a recovery that failed is `error` with the failure's own sentence, which is more
    /// useful than the crash's word.
    settle_reason: Option<String>,
    /// Whether the container step's unattached-device notice is written to the row. Only a new user-initiated
    /// create sets this; resume, recovery and update repair use the default `false`.
    record_device_notice: bool,
}

impl Provisioner {
    pub fn new(backend: Backends, database: Arc<Mutex<Database>>, events: EventWriter) -> Self {
        let exits = Exits::for_database(Arc::clone(&database), events.clone());
        Self {
            backend,
            database,
            events,
            exits,
            settle_reason: None,
            record_device_notice: false,
        }
    }

    /// Record the container step's unattached-device notice on the row; only new user creates set this.
    pub fn with_device_notice(mut self) -> Self {
        self.record_device_notice = true;
        self
    }

    /// The same provisioner, settling with `reason`.
    ///
    /// The reconcile is the only caller: a row that was `running` when the process died comes back `idle`
    /// with `interrupted` as the row's reason, and that is the one fact the page has about the turn that was
    /// cut. A row's line has room for its machine, its state and its age and nothing else, so the box over the
    /// session's terminal draws the reason as a sentence (`copy.ts`'s `INTERRUPTED_NOTICE`).
    pub fn with_settle_reason(mut self, reason: Option<&str>) -> Self {
        self.settle_reason = reason.map(str::to_string);
        self
    }

    /// Hand `session` to a background task and return immediately.
    ///
    /// The task owns everything it needs, so the caller drops its references the moment the
    /// response is built: the answer never waits for a step.
    pub fn spawn(self, session: Session) -> JoinHandle<()> {
        tokio::spawn(async move { self.run(session).await })
    }

    /// Provision `session`: the four steps in order, then `idle`, or the undo and `error`.
    ///
    /// Public so a test can await it instead of racing a spawned task; `spawn` is what
    /// production calls.
    pub async fn run(&self, session: Session) {
        let mut completed: Vec<Step> = Vec::new();
        for step in Step::ALL {
            // Somebody else may have ended this session's provisioning: a delete moves the row to
            // `deleting` whatever state it was in, and this task must then stop building
            // resources for a session that is going away. Nothing is undone — the delete's
            // `SessionBackend::delete` is what removes them, and undoing here would race it. The
            // same check runs again when the step finishes, because a step in flight when the row
            // moved is the delete's to clean up, not this provision's to undo or fail.
            if self.left_starting(&session, step) {
                return;
            }
            self.announce(&session, step).await;
            // What the step says while it works lands on the row, which is what `GET /api/sessions` and the app's
            // badge read: a container step that has to build two images takes minutes, and a `starting` row with no
            // sentence is a session that looks wedged. `noted` is how the row is put back afterwards — only a step
            // that said something has something to clear.
            let noted = Arc::new(AtomicBool::new(false));
            let notes = Some(Box::new(OnRow {
                database: Arc::clone(&self.database),
                session_id: session.id.clone(),
                noted: Arc::clone(&noted),
            }) as StepNotes);
            match self.backend.provision(&session, step, notes).await {
                Ok(provisioned) => {
                    if self.left_starting(&session, step) {
                        return;
                    }
                    if noted.load(Ordering::Relaxed) {
                        self.clear_reason(&session);
                    }
                    // Only what this provision made is this provision's to take back: a worktree step that
                    // adopted the session's existing worktree leaves it (and the commits on it) alone when
                    // a later step fails. See `Provisioned::undoable`.
                    if provisioned.undoable() {
                        completed.push(step);
                    }
                    self.record(&session, provisioned);
                    // A fresh container has not been asked to stop (spec item 6). The flag is
                    // cleared here rather than by the backend, which may not write a row (ADR-0019), and
                    // here rather than at the resume: this is the one step that makes a *new* container,
                    // and a flag left over from the last one would call its first crash an expected stop.
                    if step == Step::Container {
                        self.clear_expected_stop(&session);
                    }
                    // The last step left a process running, and its exit is the server's to record: the
                    // backend hands it over and a task of this one's watching calls `Exits::record` when
                    // it arrives (ADR-0038). Done *after* the step reported success, so a stack that
                    // never became ready has no watcher.
                    if step == Step::Pi {
                        self.supervise(&session).await;
                    }
                }
                Err(error) => {
                    let reason = error.to_string();
                    // The class the failure carries, when an image build could tell: it reaches the row's
                    // `status_fetch` beside the sentence, so a create that failed because a host was away does not
                    // read as an image that is broken (ADR-0111).
                    let fetch = error.fetch();
                    tracing::warn!(
                        target: "holosmith::provisioner",
                        session = %session.id,
                        step = step.as_str(),
                        %error,
                        "a provisioning step failed"
                    );
                    if self.left_starting(&session, step) {
                        return;
                    }
                    self.undo(&session, &completed).await;
                    self.fail(&session, reason, fetch).await;
                    return;
                }
            }
        }
        self.settle(&session).await;
    }

    /// Watch the agent process the pi step left running, and record how it ends.
    ///
    /// A task of its own rather than a branch here: this run is over once the session is `idle`, and an
    /// agent process outlives it by hours. The backend answers `None` when it has no process to supervise
    /// (the stub, and a Docker session whose launch never happened), which is not a failure.
    ///
    /// The exit's *meaning* is [`crate::exit`]'s three questions and the backend's fourth ("is this exit
    /// still about the current container?"): this task only routes the answer.
    async fn supervise(&self, session: &Session) {
        let Some(watcher) = self.backend.supervise(session).await else {
            return;
        };
        let exits = self.exits.clone();
        let session = session.clone();
        tokio::spawn(async move {
            match watcher.wait().await {
                ProcessEnd::Exited {
                    code,
                    terminal,
                    errors,
                } => exits.record(&session, code, &terminal, &errors).await,
                ProcessEnd::NotCurrent => tracing::debug!(
                    target: "holosmith::provisioner",
                    session = %session.id,
                    "the agent process that ended is not the session's current one"
                ),
            }
        });
    }

    /// Write what a step made into the row, before the next step runs.
    ///
    /// A backend cannot write the row (ADR-0019), so a step that creates something the row names answers
    /// with it and this is the writer. The worktree step writes `worktree` and `base_commit` — every reader
    /// of a session's work, the changes sheet, the mounts and the delete's teardown, names one of them. The
    /// container step writes its unattached-device notice, and only when `record_device_notice` is set (a
    /// new user create).
    ///
    /// A failed write is logged and provisioning carries on. The resource exists either way, so failing
    /// the session over a row that could not be written would undo work that succeeded; a row without the
    /// path is a reader's problem, and the next provision recomputes it from the naming rule anyway.
    fn record(&self, session: &Session, provisioned: Provisioned) {
        match provisioned {
            Provisioned::Worktree {
                path, base_commit, ..
            } => {
                let database = self.database.lock().unwrap_or_else(PoisonError::into_inner);
                if let Err(error) =
                    database
                        .sessions()
                        .set_worktree(&session.id, &path, &base_commit)
                {
                    tracing::warn!(
                        target: "holosmith::provisioner",
                        session = %session.id,
                        %error,
                        "the worktree step's record was not written to the row"
                    );
                }
            }
            Provisioned::DeviceNotice { unattached_devices } if self.record_device_notice => {
                let database = self.database.lock().unwrap_or_else(PoisonError::into_inner);
                if let Err(error) = database
                    .sessions()
                    .set_device_notice(&session.id, &unattached_devices)
                {
                    tracing::warn!(
                        target: "holosmith::provisioner",
                        session = %session.id,
                        %error,
                        "the container step's device notice was not written to the row"
                    );
                }
            }
            Provisioned::Nothing | Provisioned::DeviceNotice { .. } => {}
        }
    }

    /// Put the row's reason back once a step that wrote one has finished.
    ///
    /// A failed write is logged and provisioning carries on, for [`Self::record`]'s reason: the step succeeded either
    /// way, and a reason left behind is a stale sentence on a row that is about to move — which the next transition
    /// overwrites anyway.
    fn clear_reason(&self, session: &Session) {
        let database = self.database.lock().unwrap_or_else(PoisonError::into_inner);
        if let Err(error) = database.sessions().set_reason(&session.id, None) {
            tracing::warn!(
                target: "holosmith::provisioner",
                session = %session.id,
                %error,
                "the row's reason was not cleared after the step that wrote it"
            );
        }
    }

    /// Clear the expected-stop flag once the container step has made a new container.
    ///
    /// A failed write is logged and provisioning carries on, for [`Self::record`]'s reason: the container
    /// exists either way, and the price of a flag that was not cleared is a misclassified exit rather than
    /// a broken session.
    ///
    /// **The ordering this depends on, and how it is kept:** the *previous* container's exit must not be
    /// classified as a crash after this clear has reset the flag. It cannot be: a launch has a generation,
    /// and an exit whose generation is no longer the session's current one answers
    /// [`crate::backend::ProcessEnd::NotCurrent`] and is never classified (ADR-0039). So the
    /// ladder's immediate resume after rung two is safe without waiting for anything.
    fn clear_expected_stop(&self, session: &Session) {
        let database = self.database.lock().unwrap_or_else(PoisonError::into_inner);
        if let Err(error) = database.sessions().set_expected_stop(&session.id, false) {
            tracing::warn!(
                target: "holosmith::provisioner",
                session = %session.id,
                %error,
                "the expected-stop flag was not cleared for the new container"
            );
        }
    }

    /// Whether the session left `starting` while a provisioning step was in flight, logging the stop once.
    ///
    /// This is the boundary after a step as well as before one: a delete can move the row to `deleting` while
    /// a step is running, and the in-flight step's result — success or failure — then belongs to the delete's
    /// teardown rather than to this provision. Undoing or failing it would race the delete and ask the table
    /// for a transition the row no longer admits.
    fn left_starting(&self, session: &Session, step: Step) -> bool {
        if self.still_starting(&session.id) {
            return false;
        }
        tracing::info!(
            target: "holosmith::provisioner",
            session = %session.id,
            step = step.as_str(),
            "the session left starting, so provisioning stopped"
        );
        true
    }

    /// Whether `session_id` is still `starting`, which is the only state this task provisions.
    ///
    /// A read that fails answers `true`: an unreadable row is not evidence that somebody ended the
    /// session, and stopping on it would turn a transient lock into a session that never provisions.
    /// A row that is gone answers `false` — there is nothing left to provision.
    fn still_starting(&self, session_id: &str) -> bool {
        let database = self.database.lock().unwrap_or_else(PoisonError::into_inner);
        match database.sessions().get(session_id) {
            Ok(Some(session)) => session.status == Status::Starting,
            Ok(None) => false,
            Err(error) => {
                tracing::warn!(
                    target: "holosmith::provisioner",
                    session = session_id,
                    %error,
                    "the provisioner could not read the session"
                );
                true
            }
        }
    }

    /// Undo the steps that completed, most recent first.
    ///
    /// Best effort on purpose: a step that cannot be undone is logged and the rest still run,
    /// because leaving two partial resources behind is worse than leaving one. The stub backend
    /// records these calls even though it created nothing — the broker-backed backend's teardown is what
    /// fills the shape, and it must not be invented there first.
    async fn undo(&self, session: &Session, completed: &[Step]) {
        for step in completed.iter().rev() {
            if let Err(error) = self.backend.undo(session, *step).await {
                tracing::warn!(
                    target: "holosmith::provisioner",
                    session = %session.id,
                    step = step.as_str(),
                    %error,
                    "a provisioning step could not be undone"
                );
            }
        }
    }

    /// The success ending: `starting -> idle` through the one state function, which writes the row
    /// and emits the event in that order. `settle_reason` is the recovery's word, when there is one.
    async fn settle(&self, session: &Session) {
        self.transition(session, Trigger::PiReady, self.settle_reason.as_deref())
            .await;
    }

    /// The failure ending: `starting -> error` with `reason` and, when the step that failed was an image build and its
    /// log named one, the pinned download `fetch` that did not answer.
    async fn fail(&self, session: &Session, reason: String, fetch: Option<Fetch>) {
        self.transitioner()
            .apply_failed_logged(&session.id, &reason, fetch)
            .await;
    }

    /// One state change, with a failure logged rather than fatal: the row is the provisioner's
    /// outcome and the event is a report of it, so a refused transition (a bug) or a stopped
    /// writer must not make the task lie about what happened.
    async fn transition(&self, session: &Session, trigger: Trigger, reason: Option<&str>) {
        // The reporting is the state module's, so this runner and the turn cannot drift apart in
        // how they log a refusal.
        self.transitioner()
            .apply_logged(&session.id, trigger, reason)
            .await;
    }

    /// The one state function, wired to this provisioner's two handles.
    fn transitioner(&self) -> Transitioner {
        Transitioner::new(Arc::clone(&self.database), self.events.clone())
    }

    /// Append one step report: `session.status` with the step that is now running.
    ///
    /// A step beginning changes no state, so `from` and `to` are both `starting`; the transition
    /// itself is the state machine's, and nothing here writes the row.
    ///
    /// A failed append means the writer has stopped, which in a served process means the process
    /// is going down; the loss is logged and the provisioner carries on rather than failing a
    /// session over a dying process.
    async fn announce(&self, session: &Session, step: Step) {
        // `starting` is the state provisioning runs in: the create writes it and only this task
        // moves the row from it, so a step report can name it without reading the row back. A
        // later story that provisions after a resume writes `starting` too (spec item 8's resume
        // row), which is why this stays true rather than becoming a guess.
        let payload = SessionStatus::step(Status::Starting, step);
        let event = NewEvent {
            session_id: session.id.clone(),
            kind: SESSION_STATUS.to_string(),
            payload: payload.to_json(),
            created_at: clock::unix_now(),
        };
        if let Err(error) = self.events.append(event).await {
            tracing::error!(
                target: "holosmith::provisioner",
                session = %session.id,
                %error,
                "a session.status event was not queued"
            );
        }
    }
}

/// A step's progress sink, written where the operator reads it: the row's `status_reason`.
///
/// [`Progress`]'s two methods take a label and a phrase, and this sink drops the label: a deploy's label is its
/// report's step number, and a session has no report — the row is the report. A write that fails is logged rather than
/// raised, because a sink is an observer (the trait's own rule) and a build that is running must not be stopped by a
/// row that could not say so.
///
/// `noted` is shared with the provisioner, which is what puts the reason back when the step is over: the box is moved
/// into the step, so a flag inside it could not be read afterwards.
struct OnRow {
    database: Arc<Mutex<Database>>,
    session_id: String,
    noted: Arc<AtomicBool>,
}

impl Progress for OnRow {
    fn note(&mut self, _label: &str, phrase: &str) {
        self.noted.store(true, Ordering::Relaxed);
        let database = self.database.lock().unwrap_or_else(PoisonError::into_inner);
        if let Err(error) = database
            .sessions()
            .set_reason(&self.session_id, Some(phrase))
        {
            tracing::warn!(
                target: "holosmith::provisioner",
                session = %self.session_id,
                %error,
                "a step's progress was not written to the row"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::db::OpenOptions;
    use crate::state::sessions::NewSession;

    #[test]
    fn a_steps_note_lands_on_the_rows_reason_and_moves_no_state() {
        // The sink is what makes a minutes-long step legible, and this is the layer that can fail for it: the write,
        // and the status the write must not touch. A `starting` row that said `building hs-foo:…` is the whole of
        // what an operator sees while a build runs, and `GET /api/sessions` is where they see it.
        let directory = crate::sql::guard::TempDir::new("on-row");
        let database = Arc::new(Mutex::new(
            Database::open(
                &directory.path().join("app.db"),
                OpenOptions::default(),
                clock::unix_now(),
            )
            .expect("a database opens"),
        ));
        let session = database
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .sessions()
            .create(
                &NewSession {
                    project: "holosmith".to_string(),
                    model: "claude".to_string(),
                    thinking: "high".to_string(),
                    network: false,
                    client_key: None,
                    base_commit: None,
                },
                clock::unix_now(),
            )
            .expect("a session is creatable");
        let noted = Arc::new(AtomicBool::new(false));
        let mut sink = OnRow {
            database: Arc::clone(&database),
            session_id: session.id.clone(),
            noted: Arc::clone(&noted),
        };
        // The label is a deploy's and this sink drops it: the row's reason is the whole line.
        sink.note("image", "building hs-foo:1a2b");
        assert!(
            noted.load(Ordering::Relaxed),
            "the sink did not record that it wrote a reason"
        );
        let read = database
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .sessions()
            .get(&session.id)
            .expect("the row reads")
            .expect("the row is there");
        assert_eq!(
            read.status_reason.as_deref(),
            Some("building hs-foo:1a2b"),
            "the step's note is not the row's reason"
        );
        assert_eq!(
            read.status,
            Status::Starting,
            "a step's note moved the session's state"
        );
        // And the provisioner's clear is the same column: the sentence is the step's, not the row's for ever.
        database
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .sessions()
            .set_reason(&session.id, None)
            .expect("the reason clears");
        assert_eq!(
            database
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .sessions()
                .get(&session.id)
                .expect("the row reads")
                .expect("the row is there")
                .status_reason,
            None
        );
    }

    #[test]
    fn a_slow_image_build_sets_and_clears_the_rows_reason() {
        use crate::backend::{Backends, BrokerBackend};
        use crate::broker_client::FakeBroker;
        use crate::container::ContainerSettings;
        use crate::state::events::WriterOptions;
        use std::sync::Arc;

        let directory = crate::sql::guard::TempDir::new("progress-clear");
        let projects = directory.path().join("projects");
        let data = directory.path().join("data");
        let helper = directory.path().join("holosmith");
        let repo = projects.join("holosmith");
        let worktree = projects.join(".worktrees");
        std::fs::create_dir_all(repo.join(".git/hooks")).expect("repo");
        std::fs::write(repo.join(".git/config"), "").expect("config");
        for arguments in [
            vec!["init", "--quiet", "-b", "main", "."],
            vec![
                "-c",
                "user.name=verify",
                "-c",
                "user.email=verify@example",
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                "initial",
            ],
        ] {
            let output = std::process::Command::new("git")
                .args(&arguments)
                .current_dir(&repo)
                .output()
                .expect("git runs");
            assert!(
                output.status.success(),
                "git {arguments:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        std::fs::create_dir_all(&worktree).expect("worktrees dir");
        std::fs::create_dir_all(&data).expect("data root");
        std::fs::write(&helper, "#!/bin/sh\nexit 0\n").expect("helper");
        let database = Arc::new(Mutex::new(
            Database::open(
                &directory.path().join("app.db"),
                OpenOptions::default(),
                clock::unix_now(),
            )
            .expect("a database opens"),
        ));
        let (events, _stream) =
            crate::state::events::spawn(Arc::clone(&database), WriterOptions::default());
        let session = database
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .sessions()
            .create(
                &NewSession {
                    project: "holosmith".to_string(),
                    model: "claude".to_string(),
                    thinking: "high".to_string(),
                    network: false,
                    client_key: None,
                    base_commit: None,
                },
                clock::unix_now(),
            )
            .expect("a session is creatable");
        let fake = FakeBroker::new();
        let gate = fake.pause_session_image();
        let backend = BrokerBackend::for_test(
            ContainerSettings::at(&projects, &data),
            Arc::new(fake.clone()),
        )
        .with_helper(&helper);
        let provisioner =
            Provisioner::new(Backends::broker(backend), Arc::clone(&database), events);
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let id = session.id.clone();
        runtime.block_on(async {
            let row = session.clone();
            let task = tokio::spawn(async move {
                provisioner.run(row).await;
            });
            fake.set_image_progress(Some("building hs-holosmith:1a2b"));
            let mut saw = None;
            for _ in 0..200 {
                let reason = database
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .sessions()
                    .get(&id)
                    .expect("read")
                    .expect("row")
                    .status_reason;
                if reason.as_deref() == Some("building hs-holosmith:1a2b") {
                    saw = reason;
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            assert_eq!(
                saw.as_deref(),
                Some("building hs-holosmith:1a2b"),
                "the row never showed the image build's progress"
            );
            gate.notify_one();
            tokio::time::timeout(std::time::Duration::from_secs(10), task)
                .await
                .expect("the provisioner finishes")
                .expect("the task joins");
        });
        let row = database
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .sessions()
            .get(&id)
            .expect("read")
            .expect("row");
        assert_eq!(row.status, Status::Idle);
        assert_eq!(row.status_reason, None, "the step's note outlived the step");
    }

    #[test]
    fn the_provisioner_reports_the_state_machines_event_type() {
        assert_eq!(SESSION_STATUS, "session.status");
    }

    #[test]
    fn the_container_notice_is_recorded_only_for_a_create_origin_provisioner() {
        use crate::state::events::WriterOptions;

        let directory = crate::sql::guard::TempDir::new("notice-origin");
        let database = Arc::new(Mutex::new(
            Database::open(
                &directory.path().join("app.db"),
                OpenOptions::default(),
                clock::unix_now(),
            )
            .expect("a database opens"),
        ));
        let (events, _stream) =
            crate::state::events::spawn(Arc::clone(&database), WriterOptions::default());
        let session = database
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .sessions()
            .create(
                &NewSession {
                    project: "holosmith".to_string(),
                    model: "claude".to_string(),
                    thinking: "high".to_string(),
                    network: false,
                    client_key: None,
                    base_commit: None,
                },
                clock::unix_now(),
            )
            .expect("a session is creatable");
        let notice = || Provisioned::DeviceNotice {
            unattached_devices: vec!["esp32".to_string(), "camera".to_string()],
        };
        let read_notice = || {
            database
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .sessions()
                .get(&session.id)
                .expect("the row reads")
                .expect("the row is there")
                .device_notice
        };
        let default_provisioner = Provisioner::new(
            Backends::Stub(Default::default()),
            Arc::clone(&database),
            events,
        );
        default_provisioner.record(&session, notice());
        assert_eq!(
            read_notice(),
            None,
            "a resume/recovery provisioner recorded a notice"
        );
        let create_provisioner = default_provisioner.with_device_notice();
        create_provisioner.record(&session, notice());
        assert_eq!(
            read_notice(),
            Some(vec!["esp32".to_string(), "camera".to_string()])
        );
    }

    #[test]
    fn a_step_report_names_the_step_and_claims_no_state_change() {
        // The four progress events are the state machine's payload with `step` set and no
        // transition: `from` and `to` are the state the session is in.
        assert_eq!(
            SessionStatus::step(Status::Starting, Step::Worktree).to_json(),
            r#"{"from":"starting","to":"starting","step":"worktree","reason":null}"#
        );
    }
}
