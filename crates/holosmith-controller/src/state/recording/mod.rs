//! A session's terminal output, recorded: one row per chunk, one writer, and the pages a replay reads (ADR-0140).
//!
//! **The bytes are recorded where they arrive, not where they are shown.** The producer is the reader of the helper's
//! stdout ([`crate::agent`]'s `read_terminal`) and the stub's stand-in — never the pane's route and never only while a
//! pane is attached — so a session nobody is looking at is still a session whose screen is kept, and a pane that
//! attaches tomorrow reads it back.
//!
//! **The shape is [`crate::state::events::writer`]'s**, because it is the same problem: a `std::thread` rather than a tokio
//! task (rusqlite is blocking and a synchronous transaction on the async runtime would stall every handler sharing it),
//! a bounded `tokio::sync::mpsc` with `blocking_recv`, one transaction per batch, and the seq assigned **inside** that
//! transaction from the session's own chunk counter — `last_chunk_seq`, never `MAX(seq)`, for the reason
//! ADR-0013 gives: a derived counter rewinds when a row goes.
//!
//! **The broadcast is strictly after the commit, and here it is the producer's.** [`Recording::record`] answers only
//! once the row is committed, so the producer's fan-out to the panes (one `agent::Output::Bytes` per chunk, carrying
//! the seq) happens after the commit by construction. Two things follow, and both matter:
//!
//! - **A chunk a pane saw is a chunk a replay will find.** There is no window in which the screen holds bytes the
//!   record does not, which is the divergence replay exists to prevent.
//! - **A chunk the recording refused is not drawn either.** The producer logs it and sends nothing, because a screen
//!   the record does not have is the one thing a replay cannot reproduce; the failure is the database's, and a process
//!   whose writer has stopped is a process that is going down.
//!
//! **Backpressure lands on the producer**, which is the pipe reader: [`Recording::record`] waits while the queue is
//! full. The alternative — an unbounded queue — would let a session that prints a gigabyte grow the process's memory
//! by a gigabyte, and the bounded fan-out the panes read from is [`crate::agent::PANE_BUFFER`], never this queue.
//!
//! **Kept until the session is deleted.** There is no time bound and no per-session size bound of its own: the rows
//! live as long as the row that names them does, and [`crate::git::deleter`]'s step 3 — the session's removal — takes them
//! in the same transaction. Nothing here cuts a session's recording, and the machine's `session_disk_soft_gb` watchdog
//! does not bound it either: that measures the worktree's `du`, so the growth of this table is visible to the data
//! root's total size and to the free-space floor, and to nothing else.

mod repository;

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tokio::sync::mpsc::error::TryRecvError;
use tokio::sync::{mpsc, oneshot};

pub use repository::{Chunk, ChunkRepository, NewChunk};

use crate::clock;
use crate::state::db::Database;

/// How many chunks may queue before a producer waits. Backpressure on the producer, never on the writer.
const PRODUCER_QUEUE: usize = 1024;

const THREAD_NAME: &str = "holosmith-recording";

/// One chunk waiting to be committed, with the answer its producer waits for.
///
/// The `oneshot` is what makes [`Recording::record`] "committed, then drawn": the writer answers it after the
/// transaction returns, and never before.
struct Queued {
    chunk: NewChunk,
    recorded: oneshot::Sender<Result<i64, RecordError>>,
}

/// What the writer may vary: only how long a batch waits before it is committed.
///
/// Zero by default, and that is a decision rather than a default: a terminal's bytes are shown as they arrive, so
/// there is no window to wait out. The writer still commits one transaction per wake-up, so a burst that arrived while
/// the last commit ran shares this one's — batching under load, and one row per chunk regardless.
#[derive(Debug, Clone, Copy)]
pub struct RecordingOptions {
    /// The most a chunk waits between being queued and being committed.
    pub commit_interval: Duration,
}

impl Default for RecordingOptions {
    fn default() -> Self {
        Self {
            commit_interval: Duration::ZERO,
        }
    }
}

/// Why a repository call failed.
///
/// A sentence rather than the `rusqlite` error: the value crosses the writer thread's `oneshot`, and the man who
/// reads it is a log line. [`RepoError`] is the *editor's* error, answered to a replay that could not read a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordError {
    reason: String,
}

impl RecordError {
    fn new(reason: String) -> Self {
        Self { reason }
    }
}

impl fmt::Display for RecordError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.reason)
    }
}

impl std::error::Error for RecordError {}

/// Why a page of the recording could not be read.
#[derive(Debug)]
pub struct RepoError {
    operation: &'static str,
    source: rusqlite::Error,
}

impl RepoError {
    fn new(operation: &'static str, source: rusqlite::Error) -> Self {
        Self { operation, source }
    }
}

impl fmt::Display for RepoError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.operation, self.source)
    }
}

impl std::error::Error for RepoError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

/// One session's recorded output: the queue a producer appends to, and the pages a replay reads.
///
/// Cheap to clone, and every clone shares the one writer — the handle owns senders, not the thread, exactly as
/// [`crate::state::events::EventWriter`] does.
#[derive(Debug, Clone)]
pub struct Recording {
    sink: Sink,
}

/// Where a [`Recording`]'s bytes go.
#[derive(Debug, Clone)]
enum Sink {
    /// The writer thread, and the database a replay reads. What a served process always has.
    Durable {
        sender: mpsc::Sender<Queued>,
        database: Arc<Mutex<Database>>,
    },
    /// A counter: a terminal with no session behind it. **For a test, and only for a test.**
    Counter(Arc<std::sync::atomic::AtomicI64>),
}

/// Start the writer thread and return its handle.
///
/// The one caller is `serve` (and the test harness behind [`crate::http::AppState`]), which is also where the database
/// already is: the recording travels with the backends from there, because the producer that must record is the
/// backend's own reader.
pub fn spawn(database: Arc<Mutex<Database>>, options: RecordingOptions) -> Recording {
    let (sender, receiver) = mpsc::channel(PRODUCER_QUEUE);
    let writing = Arc::clone(&database);
    std::thread::Builder::new()
        .name(THREAD_NAME.to_string())
        .spawn(move || run(&writing, options, receiver))
        .expect("the recording writer thread is spawnable");
    Recording {
        sink: Sink::Durable { sender, database },
    }
}

impl Recording {
    /// A recording that keeps nothing and numbers what it is given: **for a test, and only for a test.**
    ///
    /// Two shapes need it and neither is a served machine: [`crate::agent::StandIn::new`], which is a terminal with no
    /// session behind it, and [`crate::backend::BrokerBackend::for_test`], which is a backend built without the
    /// database a run always has. `record` here answers a seq from a counter and `page` answers no rows, so a pane
    /// sees a live stream and no replay — which is the honest description of a terminal with no record.
    pub fn unrecorded() -> Self {
        Self {
            sink: Sink::Counter(Arc::new(std::sync::atomic::AtomicI64::new(0))),
        }
    }

    /// Queue `bytes` as one chunk of `session_id`'s recording, and answer its seq once the row is committed.
    ///
    /// The wait is deliberate in both of its halves. The queue is bounded, so this waits while it is full and the
    /// producer — the terminal's one reader — is what slows down. And the answer comes from the writer *after* the
    /// commit, so a caller that draws what this returned is drawing bytes a replay will find (ADR-0013's rule, and
    /// see this module's doc for what it buys).
    pub async fn record(&self, session_id: &str, bytes: &[u8]) -> Result<i64, RecordError> {
        let sender = match &self.sink {
            Sink::Counter(counter) => {
                return Ok(counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1);
            }
            Sink::Durable { sender, .. } => sender,
        };
        let (recorded, answer) = oneshot::channel();
        sender
            .send(Queued {
                chunk: NewChunk {
                    session_id: session_id.to_string(),
                    bytes: bytes.to_vec(),
                    created_at: clock::unix_now(),
                },
                recorded,
            })
            .await
            .map_err(|_| {
                RecordError::new(
                    "the recording's writer has stopped, so the chunk was not queued".to_string(),
                )
            })?;
        answer.await.unwrap_or_else(|_| {
            Err(RecordError::new(
                "the recording's writer stopped before the chunk was committed".to_string(),
            ))
        })
    }

    /// Up to `limit` chunks of `session_id`'s recording, after `seq`, in seq order — one page of a replay.
    ///
    /// The database's mutex is taken for this statement and released when it returns, so a caller that loops over
    /// pages holds it per page and never across the whole replay.
    pub fn page(&self, session_id: &str, seq: i64, limit: u32) -> Result<Vec<Chunk>, RepoError> {
        let database = match &self.sink {
            Sink::Counter(_) => return Ok(Vec::new()),
            Sink::Durable { database, .. } => database,
        };
        let database = database.lock().unwrap_or_else(PoisonError::into_inner);
        database.chunks().read_after(session_id, seq, limit)
    }

    /// When `session_id`'s terminal last recorded a chunk, in unix seconds, or `None` when it has recorded nothing.
    ///
    /// The idle stop's quiet rule is the reader (ADR-0141): a session still producing terminal output is a session a
    /// program is working in, whatever the row says. `None` is the honest answer in both shapes a [`Sink::Counter`]
    /// covers — a test's recording keeps no rows, and a terminal with no session behind it has nothing to say — so
    /// "nothing recorded" is what a caller hears rather than "recorded at zero".
    pub fn last_recorded_at(&self, session_id: &str) -> Result<Option<i64>, RepoError> {
        let database = match &self.sink {
            Sink::Counter(_) => return Ok(None),
            Sink::Durable { database, .. } => database,
        };
        let database = database.lock().unwrap_or_else(PoisonError::into_inner);
        database.chunks().last_recorded_at(session_id)
    }
}

/// Block for one chunk, commit the batch it belongs to, then answer every producer in it.
///
/// The loop ends when every handle has been dropped, which is how a process stops the writer without a shutdown flag.
fn run(
    database: &Arc<Mutex<Database>>,
    options: RecordingOptions,
    mut incoming: mpsc::Receiver<Queued>,
) {
    while let Some(first) = incoming.blocking_recv() {
        let batch = collect(first, &mut incoming, options.commit_interval);
        let rows = batch.len();
        let bytes: usize = batch.iter().map(|queued| queued.chunk.bytes.len()).sum();
        let mut chunks: Vec<NewChunk> = Vec::with_capacity(rows);
        let mut answers: Vec<oneshot::Sender<Result<i64, RecordError>>> = Vec::with_capacity(rows);
        for queued in batch {
            chunks.push(queued.chunk);
            answers.push(queued.recorded);
        }
        // The one transaction, with the database's mutex held only for it: an answer is what leaves this function,
        // so the lock is gone before any producer can draw.
        let committed = {
            let database = database.lock().unwrap_or_else(PoisonError::into_inner);
            database.chunks().insert_batch(&chunks)
        };
        match committed {
            Ok(assigned) => {
                // One answer per row, in the batch's own order: a chunk whose session had gone carries `None` and
                // is answered with an error, because a producer that drew it would have drawn bytes no replay will
                // find.
                for (answer, seq) in answers.into_iter().zip(assigned) {
                    let _ = answer.send(match seq {
                        Some(seq) => Ok(seq),
                        None => Err(RecordError::new(dropped_sentence())),
                    });
                }
            }
            Err(error) => {
                tracing::error!(
                    target: "holosmith::recording",
                    %error,
                    rows,
                    bytes,
                    "a batch of the terminal's output was not committed"
                );
                for answer in answers {
                    let _ = answer.send(Err(error.clone()));
                }
            }
        }
    }
}

/// The sentence a chunk gets when its own session was removed under it.
fn dropped_sentence() -> String {
    "the session was removed before its chunk committed".to_string()
}

/// `first` and everything that arrives before `interval` has passed.
///
/// Waiting out the window is what makes the interval a latency ceiling; with [`RecordingOptions`]'s zero the window
/// is already over, so this is "whatever is queued right now" — which is the batching a burst needs and no latency
/// a keystroke would feel.
fn collect(
    first: Queued,
    incoming: &mut mpsc::Receiver<Queued>,
    interval: Duration,
) -> Vec<Queued> {
    let mut batch = vec![first];
    let deadline = Instant::now() + interval;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match incoming.try_recv() {
            Ok(queued) => batch.push(queued),
            // Nothing else is queued: wait out the window rather than commit early, so a burst that is still
            // arriving joins this batch.
            Err(TryRecvError::Empty) => std::thread::sleep(remaining),
            Err(TryRecvError::Disconnected) => return batch,
        }
    }
    // Whatever arrived while the last sleep ran belongs to this batch too: the window is a deadline for starting
    // the commit, not a limit on what the commit contains.
    while let Ok(queued) = incoming.try_recv() {
        batch.push(queued);
    }
    batch
}

impl Recording {
    /// The database this recording commits to, for a test that has to write a row beside its chunks. `None` is
    /// [`Self::unrecorded`]'s shape.
    #[cfg(test)]
    fn database(&self) -> Option<&Arc<Mutex<Database>>> {
        match &self.sink {
            Sink::Durable { database, .. } => Some(database),
            Sink::Counter(_) => None,
        }
    }
}

/// A recording over a scratch database, with a fresh session row in it: what a unit test that wants a real
/// recording needs, since a chunk whose session does not exist is refused rather than recorded.
///
/// **One database per test process**, one row per call. The directory lives in a `static` because a live connection
/// must not have its file unlinked underneath it, and the row is fresh because the seq counter is the row's: two
/// tests of one binary sharing a session would share a seq sequence.
#[cfg(test)]
pub(crate) fn scratch() -> (Recording, String) {
    use std::sync::OnceLock;

    static SHARED: OnceLock<(crate::sql::guard::TempDir, Recording)> = OnceLock::new();
    let (_, recording) = SHARED.get_or_init(|| {
        let dir = crate::sql::guard::TempDir::new("recording");
        let database = Database::open(
            &dir.path().join(crate::state::db::DATABASE_FILE),
            crate::state::db::OpenOptions::default(),
            clock::unix_now(),
        )
        .expect("a fresh database opens");
        let recording = spawn(Arc::new(Mutex::new(database)), RecordingOptions::default());
        (dir, recording)
    });
    let Some(database) = recording.database() else {
        panic!("a scratch recording is durable");
    };
    let session = {
        let database = database.lock().unwrap_or_else(PoisonError::into_inner);
        database
            .sessions()
            .create(
                &crate::state::sessions::NewSession {
                    project: "holosmith".to_string(),
                    model: "claude-sonnet-4.5".to_string(),
                    thinking: "high".to_string(),
                    network: false,
                    client_key: None,
                    base_commit: None,
                },
                clock::unix_now(),
            )
            .expect("a session is created")
            .id
    };
    (recording.clone(), session)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_chunk_is_committed_before_the_producer_is_answered() {
        // The ordering the pane's fan-out relies on: when `record` returns, the row is there and a page read finds
        // it — which is what makes "what a pane saw is what a replay finds" true rather than likely.
        let (recording, session) = scratch();
        let seq = recording
            .record(&session, b"drawn")
            .await
            .expect("the chunk is recorded");
        assert_eq!(seq, 1);
        let page = recording.page(&session, 0, 10).expect("the page is read");
        assert_eq!(
            page.len(),
            1,
            "the row was not there when `record` answered"
        );
        assert_eq!(page[0].bytes, b"drawn");
    }

    #[tokio::test]
    async fn consecutive_chunks_are_separate_rows_with_strictly_increasing_seqs() {
        let (recording, session) = scratch();
        let mut seqs = Vec::new();
        for bytes in [b"one".as_slice(), b"two", b"three"] {
            seqs.push(
                recording
                    .record(&session, bytes)
                    .await
                    .expect("the chunk is recorded"),
            );
        }
        assert_eq!(seqs, [1, 2, 3]);
        let page = recording.page(&session, 0, 10).expect("the page is read");
        assert_eq!(
            page.iter()
                .map(|chunk| chunk.bytes.clone())
                .collect::<Vec<Vec<u8>>>(),
            [b"one".to_vec(), b"two".to_vec(), b"three".to_vec()],
            "the chunks were folded into one row"
        );
        assert_eq!(
            recording.page(&session, 1, 10).expect("the page").len(),
            2,
            "the keyset cursor did not advance"
        );
    }

    #[tokio::test]
    async fn the_last_recorded_at_is_the_newest_chunk_and_a_counter_records_nothing() {
        // The idle stop's quiet rule reads this through the state's recording (ADR-0141). A durable sink answers the
        // newest chunk's instant; a counter — a terminal with no session behind it, which is what a test's state and
        // a `for_test` backend carry — answers nothing recorded rather than an instant nobody wrote.
        let (recording, session) = scratch();
        assert_eq!(
            recording
                .last_recorded_at(&session)
                .expect("the read answers"),
            None,
            "a session with no chunk answered an instant"
        );
        recording
            .record(&session, b"drawn")
            .await
            .expect("the chunk is recorded");
        let page = recording.page(&session, 0, 10).expect("the page is read");
        assert_eq!(
            recording
                .last_recorded_at(&session)
                .expect("the read answers"),
            Some(page[0].created_at),
            "the answer is not the row that was recorded"
        );
        assert_eq!(
            Recording::unrecorded()
                .last_recorded_at(&session)
                .expect("a counter answers"),
            None,
            "a recording that keeps nothing claimed an instant"
        );
    }

    #[tokio::test]
    async fn a_chunk_for_a_session_that_is_gone_is_refused_rather_than_drawn() {
        // The producer is answered `Err` and therefore draws nothing: a screen holding bytes the record does not is
        // the divergence a replay cannot repair.
        let (recording, session) = scratch();
        {
            let database = recording
                .database()
                .expect("a scratch recording is durable");
            let database = database.lock().unwrap_or_else(PoisonError::into_inner);
            database.sessions().remove(&session).expect("the row goes");
        }
        assert!(recording.record(&session, b"lost").await.is_err());
        assert!(
            recording
                .page(&session, 0, 10)
                .expect("the page is read")
                .is_empty()
        );
    }
}
