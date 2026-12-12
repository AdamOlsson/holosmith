//! The agent process: pi on the terminal a container's helper owns.
//!
//! A session's container runs one process, and that process is `holosmith pty --protocol 1 -- pi …`: the helper
//! allocates a pty inside the container, runs pi on it, copies bytes in both directions and exits with pi's status
//! ([`crate::pty`], ADR-0136). This module is that client as one value: an [`Agent`] is a spawned `docker run`
//! whose stdout is **the terminal's bytes** — pi's output and pi's stderr are one stream, because both point at the
//! pty's slave — whose stdin takes frames, and whose exit code is kept until somebody asks.
//!
//! **It holds no database, no events and no config.** Writing a row is the server's (ADR-0019), so the exit goes out
//! through a [`oneshot`] the caller awaits and records with [`crate::exit::Exits`]; this module only knows that the
//! process ended and what the terminal drew.
//!
//! **"Ready" is the first bytes off the helper, not a handshake.** There is no command to send and no record to read
//! back: a program that has drawn something is running, so [`Agent::first_bytes`] waits for that, and a process that
//! draws nothing inside [`READY_TIMEOUT`] is a failed launch with a sentence. What the old handshake also proved — that
//! pi *is* pi — is asked of the image before the launch instead ([`version_of`]), once per image per process, and the
//! other question the argv depends on is asked the same way: whether the image carries the delegation extension
//! ([`subagents_in`]).
//!
//! **Two streams, and only one of them is the terminal.** The helper's stdout is the terminal's bytes and nothing
//! else — no header, no tag — because that is the stream `session.log` records. The pipe `docker run` still owns is
//! the *server's* stderr: Docker's own sentences and the helper's own refusals, which is where a launch that never
//! reached the container says why. Both are drained from the moment the process starts, because a full pipe stalls
//! it, and both are kept as a bounded tail — [`TERMINAL_TAIL`] and [`ERRORS_TAIL`] — because the whole of either can
//! be a build log.
//!
//! **Only the terminal's bytes reach the log, and the exit's reason is the code plus the last thing it drew**
//! ([`crate::exit::classify`]). A pty's stream is a drawing rather than text: its escapes and its redraws are removed
//! before a phone is shown five lines of it, which is why the classifier's sanitiser lives beside the log.
//!
//! **The terminal's bytes are one reader and many panes.** `read_terminal` is still the only reader of the helper's
//! stdout, and it publishes each chunk to a bounded [`broadcast`] before the tail keeps it: "one writer" is the stdin
//! mutex, and "many readers" is this, because a pane's connection is the pane's and the session's terminal is not.
//! `broadcast::Sender::send` never waits, so a pane that stopped reading can neither stall the reader nor the
//! program; a pane that falls [`PANE_BUFFER`] chunks behind is told it lagged rather than handed a gap, because a gap
//! in a terminal's bytes is a screen that is subtly wrong (ADR-0138).
//!
//! **The frame writer is here, and a pane is its caller.** A resize is a `TAG_RESIZE` frame carrying the session's
//! effective [`Grid`]; a pane's keystrokes are `TAG_DATA` frames, and [`Terminal::write`] is the one spelling of them —
//! through [`Agent::frame`]'s mutex, because two panes writing into one pty must not interleave a frame.
//! [`Terminal::resize`] is the second verb on the same value, and the grid it carries is the smallest attached pane's
//! ([`crate::events::StreamRegistry`], ADR-0135 D3, ADR-0139). The encoding of both is the helper's reader's, measured
//! here rather than left to a second spelling that could drift.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{Mutex as AsyncMutex, broadcast, oneshot, watch};

use crate::docker::Docker;
use crate::recording::Recording;
use crate::sessions::Session;

/// The directory under `<data>/sessions/<id>` that pi calls `PI_CODING_AGENT_DIR` (spec item 2).
pub const HOME: &str = "pi-home";

/// The file the seed is written to, and the only file this module writes into the agent directory.
pub const SETTINGS: &str = "settings.json";

/// Where the base image's npm global tree holds the delegation extension, and the path `-e` names to load it.
///
/// One value spent three times: [`crate::images::BASE_DOCKERFILE`] installs the package into this directory with `npm
/// install -g`, [`subagents_in`] asks an image whether the directory is there, and [`command`] names it after
/// [`PROGRAM`]'s words when the answer is yes. It is a constant rather than a config key because it is a fact about
/// the image, not about a machine, and the question of whether an image holds it is the image's alone: the host cannot
/// read a container's filesystem, so there is no per-session fact here — every session in one image gets one
/// identical argv, which is what lets the launch line be an allow-list ([`launch_line`]) instead of a rendering.
///
/// **A local path is loaded where it is, not copied.** pi caches the packages `-e` names from npm or git under its own
/// `tmp/extensions/`, and reads a resolved local path as it stands (measured: an `-e` naming this directory created
/// nothing under `$PI_CODING_AGENT_DIR/tmp/extensions/`, and `get_commands` answered with the package's own skills and
/// prompts, `origin: package`). So `-e` gives a session the whole package per its `package.json` manifest — the tool,
/// its skills and its prompt templates — rather than the tool alone.
pub const SUBAGENTS: &str = "/usr/local/lib/node_modules/pi-subagents";

/// The directory under the agent directory the delegation extension reads its own configuration from.
///
/// pi-subagents' path, not pi's: it resolves `$PI_CODING_AGENT_DIR/extensions/subagent/config.json` itself, so loading
/// the package from [`SUBAGENTS`] does not move it. The directory holds [`subagent_config`]'s rendering and nothing
/// else, so pi's own extension discovery — one level down, `*.ts`, `*.js`, `*/index.ts`, `*/package.json` — matches
/// none of it.
pub const SUBAGENT_CONFIG: &str = "extensions/subagent/config.json";

/// What a session's agent is told about the container it is in, written to `<pi-home>/AGENTS.md` on every start.
///
/// The product's own text, embedded for [`TEMPLATE`]'s reason: a deployment has no `prompts/` beside the executable.
/// The file is `prompts/session.md` — the repository's one copy, so the prose is a markdown file a reader can find and
/// pi's user-level instructions at once — and it carries the **environment** rather than a workflow: two short
/// sections, on every turn of every session in every project.
///
/// The second section is the one way to change that environment, the project's own recipe, because no daemon, no
/// network and no base tag the container can read make that answer unreadable from inside.
pub const INSTRUCTIONS: &str = include_str!("../../../prompts/session.md");

/// The file [`INSTRUCTIONS`] is written to, inside the agent directory.
///
/// pi's own name for user-level instructions: `<agent dir>/AGENTS.md` is applied across working directories
/// (`docs/configuration.md` in the pinned install), which is why this is the one place a session is told what its
/// container is. It is not `--append-system-prompt` and not this repository's `AGENTS.md`: the first is a launch-line
/// value that would be a per-session rendering, and the second is the project's file and belongs to the worktree.
pub const INSTRUCTIONS_FILE: &str = "AGENTS.md";

/// The seed: a template with model preferences and **no secrets** (the story's first acceptance line).
///
/// Its two keys are pi's own (`docs/settings.md`): `defaultModel` and `defaultThinkingLevel`, which are what
/// a process started *without* `--model`/`--thinking` would use. The launch passes those two flags as well
/// (see `container::SessionContainer::run_args`), so the file is the session's durable configuration and the
/// flags are how this build makes pi honour it with `PI_OFFLINE=1` — measured: a pi started with the file and
/// neither flag resolves no model at all.
///
/// Embedded rather than read from disk, because the binary is the product (item 10 §1): a deployment has
/// no `templates/` next to the executable. The two fields are patched per session from the row
/// ([`seed`]), which adds pi's `defaultProvider` beside the model when the row's model names a provider; the key
/// proxy's `models.json` is a second file written beside this one by the Docker
/// backend, because it carries the session's dummy key and is therefore not part of this
/// secret-free template.
pub const TEMPLATE: &str = include_str!("../templates/pi-home/settings.json");

/// The launch environment's four fixed variables, and why each is one.
///
/// `PI_OFFLINE=1` keeps pi from refreshing anything (item 2's D1 text), `PI_SKIP_VERSION_CHECK=1` stops its
/// `pi.dev` request, `PI_TELEMETRY=0` stops install/update telemetry, and `NO_PROXY=key-proxy,mcp-proxy` keeps both
/// proxy aliases off the egress route: a model call through the key proxy must not be handed to it (item 2 §3), and
/// a session's MCP url is plaintext on its own network, which only `HTTPS_PROXY` being the sole proxy variable set
/// keeps out of it today — a fact a url should not have to depend on (ADR-0100).
/// The two variables outside this table that are paths rather than switches are both composed by
/// [`crate::container::SessionContainer::run_args`]: `PI_CODING_AGENT_DIR`, and `GIT_CONFIG_GLOBAL` naming the
/// `gitconfig` inside it, which is what gives a session's commits an author (ADR-0103).
pub const ENVIRONMENT: [(&str, &str); 4] = [
    ("NO_PROXY", "key-proxy,mcp-proxy"),
    ("PI_OFFLINE", "1"),
    ("PI_SKIP_VERSION_CHECK", "1"),
    ("PI_TELEMETRY", "0"),
];

/// How long a launch may take to draw its first bytes.
///
/// Thirty seconds is generous for a program that has already started: pi draws its screen as soon as it has read its
/// settings, so the time is process start plus one file. A bound rather than nothing, because an agent that never
/// draws must fail its session with a sentence instead of leaving it `starting` forever.
pub const READY_TIMEOUT: Duration = Duration::from_secs(30);

/// How long one frame may take to reach the helper's stdin.
///
/// The bound a pane's keystroke waits under: the write covers the lock it takes and the bytes it copies, because the
/// thing it protects against is a process that stopped reading its stdin, which would otherwise pin the helper's
/// stdin mutex for the session's life.
pub const INPUT_TIMEOUT: Duration = Duration::from_secs(10);

/// How many bytes one read of the terminal takes.
///
/// One page and then some: large enough that a full-screen redraw is a handful of chunks, small enough that the
/// lag bound below is a number a person can picture.
const READ_CHUNK: usize = 8 * 1024;

/// How many chunks of the terminal one pane may fall behind before its connection is closed.
///
/// [`READ_CHUNK`] × this is half a megabyte of screen — several full redraws of a `yes` in a 40-column terminal,
/// which is what "a pane fell behind" looks like — and it is the same shape ADR-0013 gives the event writer's
/// subscribers: a bound on the reader, never a wait on a slow one. A pane past it is not slow, it stopped reading,
/// and the memory it would cost is the session's for as long as it is abandoned. A closed pane is legal here and
/// nothing more: the session's terminal and row are untouched, so reconnecting is the recovery (ADR-0138).
pub const PANE_BUFFER: usize = 64;

/// How much of the terminal's stream is kept for `session.log` and the exit's reason.
///
/// A tail, not a cap on what is read: the pipe is drained to the end either way (a pipe nobody reads stalls the
/// process), and only the last 64 KiB is remembered. That is more than a reason uses and enough of a crash's screen
/// to diagnose it — a prompt and the error under it are in the last lines, not the first.
pub const TERMINAL_TAIL: usize = 64 * 1024;

/// How much of `docker run`'s own stderr is kept.
///
/// The same size for the same reason, and a separate constant because the two streams say different things: Docker's
/// and the helper's sentences arrive here (an image that is not there, a protocol this build does not know), and a
/// launch that never reached the container has nothing on the terminal at all.
pub const ERRORS_TAIL: usize = 64 * 1024;

/// The `--version` argument pi answers with the release it is (`pins/pi.txt` is the other side).
pub const VERSION_ARGUMENT: &str = "--version";

/// The program the terminal runs, before the delegation extension: pi, with the project's trust decision and the
/// conversation it continues.
///
/// `--approve` is open question 9's answer: per process, visible in the launch line, and never a setting in the seed
/// — ADR-0039's "Project trust is `--approve`" says why. `--mode rpc` and `--no-session` are gone (ADR-0135 D1): pi
/// is interactive on a terminal, and the session file it writes under the seeded pi-home is what makes its own
/// `/resume` work.
///
/// `--continue` is on **every** launch, a create's as well as a resume's (ADR-0185), because a resume is one more
/// `docker run` of this same argv ([`crate::backend::docker::DockerBackend`]'s `resume`): without it a resumed
/// session is a brand-new conversation, with the turns pi drew before the stop gone from pi's view and not only from
/// the screen. pi's own choice is `continueRecent`: the newest top-level `*.jsonl` under
/// `<pi-home>/sessions/--work--/`, the newest by mtime, a file whose header cannot be read skipped rather than fatal,
/// and no descent into a directory — so a delegation's children cannot be picked. It falls back to a fresh session
/// when that directory holds no session file, which is what a create's pi-home is (and pi writes its session file
/// lazily, so a session stopped before pi drew anything leaves none), so a create is byte for byte the create it was.
///
/// [`command`] adds the row's `--model` and `--thinking` after these words, and they still win over a continued
/// session's stored model: the row is the source of truth, and what pi then repaints is the conversation whose model
/// the row has just chosen.
///
/// `-e` loads the image's delegation extension ([`SUBAGENTS`]), which is what lets a session hand part of a ticket to a
/// child agent. It is **not** discovered ambiently and it is not inherited: a child is a fresh pi process, and
/// pi-subagents has a declared way to give one an extension (`subagents.defaultSubagentOnlyExtensions`), which this
/// build does not use. The words are not here because they are conditional: an image without the package must not be
/// given them at all — measured in `pi-agent:local`, which carries pi and no extension, `pi --approve -e <that path>`
/// prints `Error: Failed to load extension "…": Extension path does not exist: …` and **exits without starting the
/// TUI**, so an image with no extension would never reach a session. [`command`] inserts them at the end of
/// [`PROGRAM`]'s words — `pi --approve --continue -e <path>` — when [`subagents_in`] says the image carries the
/// directory, which is one answer per image rather than one per session.
pub const PROGRAM: [&str; 3] = ["pi", "--approve", "--continue"];

/// The command a session's container runs, after the image: the helper, its protocol, and pi on the terminal it
/// owns.
///
/// **The helper is named by the path it is mounted at**, not by its file name: the sixth mount binds the release's
/// own file at its own host path ([`crate::container::Mounts::helper`]), which is where a container finds it. That is
/// the one place the path comes from, so this function takes it as an argument rather than reaching for it.
///
/// The three words after the image are the launch: `pty` is the subcommand, `--protocol` is the frame protocol both
/// ends ship with ([`crate::pty::PROTOCOL`]), and `--` ends the helper's own arguments so everything after it belongs
/// to pi. The row's `--model` and `--thinking` go there with pi for the reason they always did: measured with
/// `PI_OFFLINE=1`, a pi started without them resolves no model, so the picker's choice has to be on the command line
/// and not only in the seeded settings file.
///
/// `-i` without `-t` stays the container's lifecycle ([`crate::container::SessionShape::lifecycle`]), and the
/// terminal is the helper's: Docker refuses to attach a terminal to a caller that has none, and the grid is inside the
/// container where the CLI cannot reach it (ADR-0135 D4, ADR-0136).
///
/// `subagents` is [`subagents_in`]'s answer for the image this container runs, and it is an argument rather than a
/// question asked here because the answer is the *image's*: the two words go after [`PROGRAM`]'s, which is where pi's
/// own options begin and before the row's `--model` and `--thinking`, so the vector is one shape per image and a
/// session's own choices never move them.
pub fn command(helper: &Path, model: &str, thinking: &str, subagents: bool) -> Vec<String> {
    let mut command = vec![
        helper.display().to_string(),
        "pty".to_string(),
        "--protocol".to_string(),
        crate::pty::PROTOCOL.to_string(),
        "--".to_string(),
    ];
    command.extend(PROGRAM.map(str::to_string));
    if subagents {
        command.push("-e".to_string());
        command.push(SUBAGENTS.to_string());
    }
    command.push("--model".to_string());
    command.push(model.to_string());
    command.push("--thinking".to_string());
    command.push(thinking.to_string());
    command
}

/// `<data>/sessions/<id>/pi-home`: the directory pi reads its configuration from (spec item 2).
pub fn home(data_root: &Path, session_id: &str) -> PathBuf {
    crate::exit::session_dir(data_root, session_id).join(HOME)
}

/// Make sure `home` exists and holds a seed, and answer what was done.
///
/// **Seed only what is not there.** A resume finds the directory the previous container left — with the
/// files pi itself wrote into it (`auth.json`, `models-store.json`, and the session file under `sessions/` that
/// [`PROGRAM`]'s `--continue` is what asks for) — and overwriting them would be this
/// module deciding that the agent's own state is disposable. `models.json` is the exception, and it is
/// written by the backend rather than here: it carries the session's dummy key, which must follow the key
/// store on a resume. The row cannot change a session's model or
/// thinking after the create (no endpoint does), so a settings file that is already there is still the
/// right one, and one that is not is written from [`TEMPLATE`] with the row's two preferences.
///
/// A failure is returned rather than logged: the container's mount of this directory is the next thing that
/// needs it, and `Mounts::check` would report the missing source as a container problem rather than the
/// filesystem problem it is.
pub fn ensure_home(home: &Path, session: &Session) -> io::Result<Created> {
    std::fs::create_dir_all(home)?;
    let settings = home.join(SETTINGS);
    if settings.exists() {
        return Ok(Created::AlreadyThere);
    }
    std::fs::write(&settings, seed(session))?;
    Ok(Created::Seeded)
}

/// What [`ensure_home`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Created {
    /// The directory was there with its seed: a resume, or a second container for one session.
    AlreadyThere,
    /// The directory and its seed were written.
    Seeded,
}

/// The text a start writes to [`SUBAGENT_CONFIG`]: pi-subagents' own two keys, from the machine's `[agent]` section.
///
/// The shape is pi-subagents' rather than this build's, and it is an object of two numbers and nothing else:
/// `timeoutMs` is the run-level deadline a subagent launch defaults to, and `checkpointBeforeDeadlineMs` is how long
/// before that deadline the child is asked to checkpoint and stop. Both are millisecond integers with a unit in the
/// config key's **name** and a bare number here, which is the house rule for a value with a unit (`idle_stop_min`).
///
/// The file names no path the package loads from, so `-e` does not move it: pi-subagents resolves this path under
/// `PI_CODING_AGENT_DIR` itself.
pub fn subagent_config(agent: &crate::config::Agent) -> String {
    format!(
        "{{\n  \"timeoutMs\": {},\n  \"checkpointBeforeDeadlineMs\": {}\n}}\n",
        agent.subagent_timeout_ms, agent.subagent_checkpoint_ms
    )
}

/// The seed for `session`: the template, with the row's model, thinking level and — when the row's model names a
/// provider — that provider too.
///
/// Built as JSON rather than by formatting the template, so a model id with a quote in it cannot make the
/// file unreadable. A template that does not parse is a bug in the embedded file, not a runtime condition,
/// so the fallback is the two keys and nothing else — the values are what the row asked for either way.
///
/// **A `provider/model` request becomes two settings, split at the first `/`.** `defaultProvider` is pi's own key
/// beside `defaultModel` (`docs/settings.md`, and `settings-schema.d.ts` in the pinned install), and the split is
/// what makes the operator's model the one they meant: a bare id is resolved across every provider that has a key,
/// and pi's resolver answers several candidates with `status: "ambiguous"` rather than a model. `opencode-go/…` is
/// the shape the default provider is measured with, so `opencode-go/claude-haiku-5-5` seeds
/// `defaultProvider: "opencode-go"` and `defaultModel: "claude-haiku-5-5"`. The tail keeps any further `/`: it is
/// the provider's own model id. A model with no `/` (or with an empty half) writes the template's two keys and no
/// `defaultProvider`, so a bare id is resolved exactly as it was and is never a refusal. The launch line's `--model`
/// keeps the whole string either way, so the flag and this file name the same model.
pub fn seed(session: &Session) -> String {
    let mut document: Value = serde_json::from_str(TEMPLATE).unwrap_or_else(|_| json!({}));
    if let Some(object) = document.as_object_mut() {
        match session.model.split_once('/') {
            Some((provider, model)) if !provider.is_empty() && !model.is_empty() => {
                object.insert("defaultProvider".to_string(), json!(provider));
                object.insert("defaultModel".to_string(), json!(model));
            }
            _ => {
                object.insert("defaultModel".to_string(), json!(session.model));
            }
        }
        object.insert("defaultThinkingLevel".to_string(), json!(session.thinking));
    }
    let mut text = serde_json::to_string_pretty(&document).unwrap_or_default();
    text.push('\n');
    text
}

/// The launch line `session.log` records, built from an allow-list of fields.
///
/// **Nothing here is scrubbed, because nothing here can be a secret**: the line is assembled from the
/// fields below and no others, so no environment value, no key and no command line the operator did not
/// choose can reach it. That is the honest way to promise "redacted" — a filter over arbitrary text is a
/// filter that misses the next secret somebody adds.
///
/// It answers "which command did we run, as whom, with which versions" — the first question a failed
/// launch asks — and it is written *before* the process starts, so a launch that fails has one too.
/// `subagents` is there for that reason: the argv depends on the image, so the line names the answer
/// [`subagents_in`] gave, and a session running without the delegation tool says so where an operator reads it.
pub fn launch_line(
    image: &str,
    version: &str,
    subagents: bool,
    session: &Session,
    home: &Path,
    helper: &Path,
) -> String {
    let delegation = if subagents {
        "subagents present"
    } else {
        "subagents absent"
    };
    format!(
        "launched {image} (pi {version}, {delegation}) for session {id}: {} in {} — model {model}, thinking \
         {thinking}, project trust approved",
        command(helper, &session.model, &session.thinking, subagents).join(" "),
        home.display(),
        id = session.id,
        model = session.model,
        thinking = session.thinking,
    )
}

/// How a launched agent's process ended, as the process itself reported it.
///
/// Not to be confused with [`crate::exit::Exit`], which is what an exit *means* for the row: this is the code, the
/// last of what the terminal drew, and the last of what `docker run` said, and that is the classifier's three answers
/// over them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ended {
    /// The container's exit code, as `docker run -i` reports it: the CLI's own code *is* the container's
    /// (`--detach` is what would hide it). A process killed by a signal answers `128 + the signal`, and the helper
    /// exits with pi's status, so this is pi's code.
    pub code: i32,
    /// The tail of the terminal's bytes, at most [`TERMINAL_TAIL`] bytes: what pi drew, escape sequences and all.
    pub terminal: String,
    /// The tail of `docker run`'s own stderr, at most [`ERRORS_TAIL`] bytes: the CLI's sentences and the helper's
    /// refusals, which is all a launch that never reached the container has to say.
    pub errors: String,
}

/// Why the helper did not draw anything, or did not take a frame.
#[derive(Debug)]
pub enum AgentError {
    /// A frame could not be written: the helper is gone.
    Write(io::Error),
    /// The terminal drew nothing in time.
    Timeout(Duration),
    /// The process ended before the terminal drew anything.
    Closed,
}

impl fmt::Display for AgentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Write(error) => write!(f, "the helper's stdin could not be written ({error})"),
            Self::Timeout(duration) => write!(
                f,
                "the terminal drew nothing within {} seconds",
                duration.as_secs_f32()
            ),
            Self::Closed => f.write_str("the helper ended before the terminal drew anything"),
        }
    }
}

impl std::error::Error for AgentError {}

/// How far the terminal has got, as the reader publishes it and [`Agent::first_bytes`] waits for it.
///
/// A watch rather than a channel: the reader's answer is a state, and a state is what a late waiter needs
/// immediately — a subscriber that arrived after the first byte must not wait for the second one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Readiness {
    /// Nothing yet.
    Quiet,
    /// At least one byte has come off the terminal.
    Drawn,
    /// The terminal's stream ended **before anything was drawn**: a process that never started, which is what a
    /// failed launch looks like when the program dies on its first instruction.
    Ended,
}

/// What a pane receives from a terminal: bytes as they were drawn, and then one end.
///
/// One enum rather than a channel of bytes beside a flag, because the order *is* the fact: a pane that learned
/// "ended" before the last chunk would drop it, and a terminal's last bytes are usually its most interesting ones.
///
/// **A chunk carries the seq the recording gave it**, because the record is the terminal and this fan-out is a view
/// of it: a pane that is replaying the rows it has already been sent dedupes on that number, and a pane that never
/// replays still needs the two to be one stream. A chunk is published here only after its row has committed
/// ([`crate::recording`]), so the byte a pane draws is a byte a reconnect will find (ADR-0140).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    /// Bytes the terminal drew, in the order it drew them, with the seq their row carries.
    Bytes { seq: i64, bytes: Vec<u8> },
    /// The terminal's stream ended. Nothing follows, and a pane that receives this closes; a pane that subscribed
    /// after it was published is closed by [`Terminal::end_signal`].
    Ended,
}

/// A launched agent: the helper's stdin, what its terminal has drawn, and the panes attached to it.
///
/// The process itself belongs to the task [`Agent::launch`] spawns, because a `Child` has to be waited on exactly
/// once and the value that does it must be the one that also collects the two streams and hands the exit to the
/// server. That is why the exit's receiver comes back from [`Agent::launch`] beside the agent rather than out of it:
/// the process is the task's, and the report is the caller's.
pub struct Agent {
    stdin: AsyncMutex<tokio::process::ChildStdin>,
    /// Where the terminal's reader publishes what it has done, so a launch can tell "drawn" from "still starting".
    drawn: watch::Sender<Readiness>,
    /// Every chunk the terminal drew, for the panes attached to it; the reader holds the other sender.
    output: broadcast::Sender<Output>,
    /// The terminal's end: the flag [`Self::live`] reads, and the signal a pane watches ([`Terminal::end_signal`]).
    end: watch::Sender<bool>,
    session_id: String,
}

impl fmt::Debug for Agent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Agent")
            .field("session_id", &self.session_id)
            .finish_non_exhaustive()
    }
}

impl Agent {
    /// Spawn `command` and start reading the terminal and the CLI's stderr.
    ///
    /// The two readers start here rather than when somebody first asks, because both pipes block the child when they
    /// fill. `kill_on_drop` is set: the process is a container's stdio, and a `docker run` left behind by a dropped
    /// task would keep a container alive with nobody to talk to it. Closing the helper's stdin is what ends the
    /// session it owns (`crate::pty`), and it is what a dropped `Agent` does.
    ///
    /// The answer is the agent and the receiver its exit will arrive on. The exit is sent **after** both readers
    /// have ended, so a caller cannot be told the process ended while the terminal's last bytes are still in a pipe.
    ///
    /// `recording` is the session's recorder, and the terminal's reader is where the bytes are recorded: the reader is
    /// the one place they arrive, so a session nobody is watching is recorded exactly as one with a pane is
    /// (ADR-0140).
    pub fn launch(
        command: std::process::Command,
        session_id: &str,
        recording: Recording,
    ) -> io::Result<(Self, oneshot::Receiver<Ended>)> {
        let mut command = tokio::process::Command::from(command);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = command.spawn()?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("the launched process has no stdin to write to"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("the launched process has no stdout to read"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| io::Error::other("the launched process has no stderr to read"))?;

        let (drawn, _) = watch::channel(Readiness::Quiet);
        let (output, _) = broadcast::channel(PANE_BUFFER);
        let (end, _) = watch::channel(false);
        let (exit, exit_rx) = oneshot::channel();
        let session = session_id.to_string();
        let reader_drawn = drawn.clone();
        let reader_output = output.clone();
        let reader_end = end.clone();
        let reader_session = session.clone();
        tokio::spawn(async move {
            let reader = tokio::spawn(read_terminal(
                stdout,
                reader_drawn,
                reader_output,
                reader_end,
                recording,
                reader_session,
            ));
            let errors = tokio::spawn(read_errors(stderr));
            let code = match child.wait().await {
                Ok(status) => exit_code(&status),
                Err(error) => {
                    tracing::warn!(
                        target: "holosmith::agent",
                        session = %session,
                        %error,
                        "the agent's process could not be waited on"
                    );
                    -1
                }
            };
            // The CLI's stderr first: it closes when the process is gone, so it cannot wait on the process's own
            // lifetime and its sentences are the ones a launch that never drew has to show. The terminal's reader
            // ends when its pipe closes as well, which the helper holds open until the last byte is written.
            let errors = errors.await.unwrap_or_default();
            let terminal = reader.await.unwrap_or_default();
            if exit
                .send(Ended {
                    code,
                    terminal,
                    errors,
                })
                .is_err()
            {
                tracing::debug!(
                    target: "holosmith::agent",
                    session = %session,
                    code,
                    "the agent exited and nobody was waiting to record it"
                );
            }
        });

        Ok((
            Self {
                stdin: AsyncMutex::new(stdin),
                drawn,
                output,
                end,
                session_id: session_id.to_string(),
            },
            exit_rx,
        ))
    }

    /// Whether the terminal's stream is still open, which is what "this session has a terminal" means.
    ///
    /// The reader sets the end signal when its pipe ends, and it is the same signal a pane watches
    /// ([`Terminal::end_signal`]) rather than a second flag beside it, so the two cannot disagree about whether a
    /// terminal is attachable. The answer narrows the race and cannot close it: a terminal can end between this
    /// reading and a pane's subscription, which is why the pane arms on the signal rather than on the bytes alone —
    /// the bytes replay nothing, so a pane opened a moment after the end would otherwise wait forever.
    pub fn live(&self) -> bool {
        !*self.end.borrow()
    }

    /// Wait until the terminal has drawn something, which is what "this session's agent is running" means.
    ///
    /// The first bytes, not a handshake: there is no command in this protocol and no answer to correlate, and a
    /// program that has drawn is a program that started. A process whose stream ends before it draws is
    /// [`AgentError::Closed`], and one that draws nothing inside [`READY_TIMEOUT`] is [`AgentError::Timeout`].
    pub async fn first_bytes(&self) -> Result<(), AgentError> {
        let mut drawn = self.drawn.subscribe();
        let wait = async {
            loop {
                let state = *drawn.borrow_and_update();
                match state {
                    Readiness::Quiet => {}
                    Readiness::Drawn => return Ok(()),
                    Readiness::Ended => return Err(AgentError::Closed),
                }
                if drawn.changed().await.is_err() {
                    return Err(AgentError::Closed);
                }
            }
        };
        match tokio::time::timeout(READY_TIMEOUT, wait).await {
            Ok(answer) => answer,
            Err(_) => Err(AgentError::Timeout(READY_TIMEOUT)),
        }
    }

    /// One frame on the helper's stdin: a tag byte, a big-endian `u32` length, then the body.
    ///
    /// The one spelling of the write. [`crate::pty::read_frame`] is the other end of it, and the two are one
    /// protocol: the tag decides the body's meaning ([`crate::pty::TAG_DATA`] bytes for the terminal,
    /// [`crate::pty::TAG_RESIZE`] a row count and a column count), and an unknown one is the helper's refusal rather
    /// than a dropped frame.
    pub async fn frame(&self, tag: u8, body: &[u8]) -> Result<(), AgentError> {
        let mut frame = Vec::with_capacity(crate::pty::HEADER + body.len());
        frame.push(tag);
        frame.extend_from_slice(&(body.len() as u32).to_be_bytes());
        frame.extend_from_slice(body);
        let written = tokio::time::timeout(INPUT_TIMEOUT, async {
            let mut stdin = self.stdin.lock().await;
            stdin.write_all(&frame).await?;
            stdin.flush().await
        })
        .await;
        match written {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(AgentError::Write(error)),
            Err(_) => Err(AgentError::Timeout(INPUT_TIMEOUT)),
        }
    }

    /// Set the terminal's grid, as a [`crate::pty::TAG_RESIZE`] frame on the helper's stdin.
    ///
    /// **The pane's loop is the caller**, and what it writes is the session's effective grid rather than the grid its
    /// own browser reported (ADR-0139): the smallest attached pane's wins, so the pane that reported the larger grid
    /// writes the smaller one too, and the helper drops a grid it already has.
    ///
    /// **A grid that arrives before the program has drawn is the normal case.** The frame is on stdin whether or not
    /// pi has painted yet — the pty's grid is what the next paint reads — so there is nothing here to order against a
    /// first frame of output.
    pub async fn resize(&self, grid: Grid) -> Result<(), AgentError> {
        let mut body = [0_u8; crate::pty::RESIZE_BYTES as usize];
        body[..2].copy_from_slice(&grid.rows.to_be_bytes());
        body[2..].copy_from_slice(&grid.cols.to_be_bytes());
        self.frame(crate::pty::TAG_RESIZE, &body).await
    }
}

/// The grid a terminal draws for: the columns and rows a program lays its screen out in.
///
/// One value wherever a grid travels, because this pair is the thing that gets read the wrong way round: `TIOCSWINSZ`
/// takes rows before columns ([`crate::pty::RESIZE_BYTES`]), and a browser's terminal reports columns first. Named
/// fields make each spelling say which number it is, and [`Grid::smallest`] is the rule the session's grid follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
    pub cols: u16,
    pub rows: u16,
}

impl Grid {
    /// The grid two panes can both show: the smaller of each dimension.
    ///
    /// Per dimension rather than per pane, which is what makes the answer well defined when two clients disagree
    /// about one axis and not the other — a phone turned sideways is wider than a laptop's letterboxed pane and much
    /// shorter — and it is the same minimum taken over any number of panes (ADR-0135 D3).
    pub fn smallest(self, other: Self) -> Self {
        Self {
            cols: self.cols.min(other.cols),
            rows: self.rows.min(other.rows),
        }
    }
}

/// One pane's end of a session's terminal: the bytes the terminal draws, and the two ways to write into it.
///
/// The two directions are one value because they are one lifetime (ADR-0138): a keystroke written into a pty that
/// has gone is a keystroke lost with no error, so the write answers the failure instead of swallowing it. Cheap to
/// clone, and two clones share the same output and the same serialised input — which is what makes "one writer" a
/// property of the value rather than of a caller that remembers.
#[derive(Debug, Clone)]
pub struct Terminal {
    output: broadcast::Sender<Output>,
    end: watch::Sender<bool>,
    input: Input,
}

/// Where a [`Terminal`]'s bytes are written.
#[derive(Debug, Clone)]
enum Input {
    /// A running helper: every byte is a [`crate::pty::TAG_DATA`] frame and a grid a [`crate::pty::TAG_RESIZE`] one,
    /// on the process's one stdin writer.
    Agent(Arc<Agent>),
    /// A terminal with no process behind it: the stub backend's stand-in, which records what it is given.
    StandIn(StandIn),
}

impl Terminal {
    /// The terminal a running agent owns.
    pub fn of(agent: Arc<Agent>) -> Self {
        Self {
            output: agent.output.clone(),
            end: agent.end.clone(),
            input: Input::Agent(agent),
        }
    }

    /// What this terminal draws from now on, in order.
    ///
    /// A subscription starts at the current end of the stream: `broadcast::Sender::subscribe` receives what is
    /// published after it, so nothing is replayed and a pane opened now sees the screen from now on. That is also why
    /// the end is a second signal — a subscription made after [`Output::Ended`] was published receives nothing at all,
    /// not even the end — and why a pane reads both ([`Self::end_signal`]).
    pub fn subscribe(&self) -> broadcast::Receiver<Output> {
        self.output.subscribe()
    }

    /// The terminal's end, as a signal a pane that subscribed *after* it still observes.
    ///
    /// The two answers a drainer needs: a pane watching before the end is told by `changed`, and one that arrives
    /// after it reads the channel's current value — `false` while the terminal draws, `true` once it has ended. Both
    /// are the same fact [`Output::Ended`] carries, read where that message cannot reach (ADR-0138).
    pub fn end_signal(&self) -> watch::Receiver<bool> {
        self.end.subscribe()
    }

    /// Write `bytes` into the terminal, as the keyboard would.
    pub async fn write(&self, bytes: &[u8]) -> Result<(), AgentError> {
        match &self.input {
            Input::Agent(agent) => agent.frame(crate::pty::TAG_DATA, bytes).await,
            Input::StandIn(stand_in) => {
                stand_in.record(bytes);
                Ok(())
            }
        }
    }

    /// Set the grid the terminal draws for, as the session's effective one.
    ///
    /// The same asymmetry [`Self::write`] has, one verb over: a launched agent is a frame on the helper's stdin, and a
    /// stand-in records the grid it was handed. Every attached pane writes the value it sees rather than only the pane
    /// that reported it, which is what the helper's no-op drop pays for (ADR-0139).
    pub async fn resize(&self, grid: Grid) -> Result<(), AgentError> {
        match &self.input {
            Input::Agent(agent) => agent.resize(grid).await,
            Input::StandIn(stand_in) => {
                stand_in.resize(grid);
                Ok(())
            }
        }
    }
}

/// A terminal with no process behind it: the stub backend's stand-in, and the only terminal a test can drive by hand.
///
/// The stub provisions nothing (ADR-0015), so a pane on a stub session has no helper to attach to and nothing to
/// write a frame at. What it needs from a terminal is the same two directions and no more — the bytes it draws, the
/// bytes it takes and the grid it draws for — so that is what this is, in memory. It ships rather than living in
/// `tests/` because `serve --backend stub` is a mode an operator runs; the stub has no stand-in unless somebody asks
/// for one, so a demo session's pane is refused and a test's is drivable.
#[derive(Debug, Clone)]
pub struct StandIn {
    inner: Arc<StandInState>,
    /// Where this terminal's bytes are recorded.
    ///
    /// A session's stand-in has the real recording (ADR-0140). One a unit test made with [`Self::new`] has
    /// [`Recording::unrecorded`], which numbers its chunks and keeps no rows: a terminal with no session behind it,
    /// whose screen its own [`Terminal`] is the only reader of.
    recording: Recording,
    session_id: String,
}

#[derive(Debug)]
struct StandInState {
    output: broadcast::Sender<Output>,
    end: watch::Sender<bool>,
    received: Mutex<Vec<u8>>,
    resizes: Mutex<Vec<Grid>>,
}

impl Default for StandIn {
    fn default() -> Self {
        Self::new()
    }
}

impl StandIn {
    /// A stand-in with nothing drawn and nothing received, and a recording that keeps nothing: a terminal with no
    /// session behind it.
    pub fn new() -> Self {
        Self {
            inner: Arc::new(StandInState {
                output: broadcast::channel(PANE_BUFFER).0,
                end: watch::channel(false).0,
                received: Mutex::new(Vec::new()),
                resizes: Mutex::new(Vec::new()),
            }),
            recording: Recording::unrecorded(),
            session_id: String::new(),
        }
    }

    /// A stand-in whose bytes are `session_id`'s recording: the stub's shape, where the terminal is a demo's but the
    /// record is real (ADR-0140).
    ///
    /// One value with a stand-in's, because the two directions are the same whether or not a session is behind them:
    /// [`Self::draw`] is what the program would print, and it is recorded where it is drawn rather than where it is
    /// shown — which is what makes a pane that attaches afterwards see the screen.
    pub fn recorded(session_id: &str, recording: Recording) -> Self {
        Self {
            recording,
            session_id: session_id.to_string(),
            ..Self::new()
        }
    }

    /// The terminal a pane attaches to.
    pub fn terminal(&self) -> Terminal {
        Terminal {
            output: self.inner.output.clone(),
            end: self.inner.end.clone(),
            input: Input::StandIn(self.clone()),
        }
    }

    /// Draw `bytes`, as the terminal's program would: the session's recording keeps them, and every attached pane
    /// receives them, in order.
    ///
    /// **Recorded first, then drawn**, which is the one ordering the recording's rule allows: a pane's screen and the
    /// record are the same bytes, so a chunk the record refused is not drawn either (the failure is logged, and a
    /// process whose writer has stopped is a process that is going down). `Err` from the broadcast means nobody is
    /// attached yet, which is a fact about the caller's timing rather than a failure: what a pane that arrives later
    /// sees is the recording, and that is the point.
    pub async fn draw(&self, bytes: &[u8]) {
        let seq = match self.recording.record(&self.session_id, bytes).await {
            Ok(seq) => seq,
            Err(error) => {
                tracing::error!(
                    target: "holosmith::agent",
                    session = %self.session_id,
                    %error,
                    "a chunk of the terminal's output was not recorded, so it is not drawn"
                );
                return;
            }
        };
        let _ = self.inner.output.send(Output::Bytes {
            seq,
            bytes: bytes.to_vec(),
        });
    }

    /// End the stream, so every attached pane is told the terminal went away.
    ///
    /// The message first and the signal second, in that order: a pane already subscribed receives [`Output::Ended`]
    /// after the last chunk it was sent, and one that attaches afterwards is closed by the signal — the broadcast
    /// replays nothing, so without it a late pane would wait on a terminal that has already gone.
    pub fn end(&self) {
        let _ = self.inner.output.send(Output::Ended);
        self.inner.end.send_replace(true);
    }

    /// Everything written into this terminal so far, in order.
    pub fn received(&self) -> Vec<u8> {
        self.inner
            .received
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Every grid set on this terminal so far, in order.
    ///
    /// A list rather than the last value, because what a resize rule has to get right is how *many* grids a chatty
    /// client costs: a report naming the grid the terminal already has must add nothing here.
    pub fn resizes(&self) -> Vec<Grid> {
        self.inner
            .resizes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn record(&self, bytes: &[u8]) {
        self.inner
            .received
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
    }

    fn resize(&self, grid: Grid) {
        self.inner
            .resizes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(grid);
    }
}

/// The exit code `docker run -i` reports, with a signal's spelled the way a shell does.
fn exit_code(status: &std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(9))
}

/// Read the terminal's stream to the end, keeping the last [`TERMINAL_TAIL`] bytes, publishing every chunk to the
/// agents' panes, and publish what it has done.
///
/// Draining is the point — a full pipe stalls the process — and the tail is what `session.log` and the row's reason
/// want. A chunk that would overflow the tail drops from the front, which can cut an escape sequence in half; the
/// log is a tail of a stream (`crate::exit::classify` takes the readable end of it), and nothing here pretends the
/// bytes have boundaries. The panes are the other half of draining: `send` never waits, so a chunk is moved into the
/// ring once, each attached pane clones it when it reads, and nothing here can be made to wait by one (ADR-0138).
async fn read_terminal(
    stdout: tokio::process::ChildStdout,
    drawn: watch::Sender<Readiness>,
    output: broadcast::Sender<Output>,
    end: watch::Sender<bool>,
    recording: Recording,
    session_id: String,
) -> String {
    let mut reader = stdout;
    let mut kept: Vec<u8> = Vec::new();
    let mut chunk = vec![0_u8; READ_CHUNK];
    let mut drew = false;
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) => break,
            Ok(read) => {
                // Recorded first, and the recording's answer is what a pane is drawn to: a chunk is published here
                // only once its row has committed, so the screen and the record are the same bytes and a reconnect
                // finds everything a pane was shown (ADR-0140). The wait is the queue's backpressure, on this reader
                // rather than on a bounded ring.
                match recording.record(&session_id, &chunk[..read]).await {
                    Ok(seq) => {
                        // A `send` that never waits: a pane that fell behind is a `Lagged` on its own receiver,
                        // not a stall here.
                        let _ = output.send(Output::Bytes {
                            seq,
                            bytes: chunk[..read].to_vec(),
                        });
                    }
                    Err(error) => tracing::error!(
                        target: "holosmith::agent",
                        session = %session_id,
                        %error,
                        "a chunk of the terminal's output was not recorded, so it is not drawn"
                    ),
                }
                kept.extend_from_slice(&chunk[..read]);
                if kept.len() > TERMINAL_TAIL {
                    let overflow = kept.len() - TERMINAL_TAIL;
                    kept.drain(..overflow);
                }
                // A late subscriber must see this rather than wait for the next chunk: the state is what it asks.
                // `Drawn` is sticky — a program that drew and then quit was still ready, and the exit is the other
                // receiver's news.
                drew = true;
                drawn.send_replace(Readiness::Drawn);
            }
            Err(error) => {
                tracing::warn!(
                    target: "holosmith::agent",
                    session = %session_id,
                    %error,
                    "the terminal's stream could not be read"
                );
                break;
            }
        }
    }
    if !drew {
        drawn.send_replace(Readiness::Ended);
    }
    // The end is a message and not a dropped sender: this `Agent` holds a sender for as long as the registry entry
    // lives, so a pane has to be told the stream ended — after its last chunk, which is why it is one enum. The
    // signal after it is the same fact for a pane that subscribes later, which that message cannot reach.
    let _ = output.send(Output::Ended);
    end.send_replace(true);
    String::from_utf8_lossy(&kept).into_owned()
}

/// Drain `docker run`'s stderr to the end, keeping the last [`ERRORS_TAIL`] bytes.
///
/// This is not the terminal and not pi: it is the CLI's own sentences and the helper's refusals, which is what a
/// launch that never reached the container has to say. A chunk that would overflow the tail drops from the front.
async fn read_errors(stderr: tokio::process::ChildStderr) -> String {
    let mut reader = stderr;
    let mut kept: Vec<u8> = Vec::new();
    let mut chunk = vec![0_u8; READ_CHUNK];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) => break,
            Ok(read) => {
                kept.extend_from_slice(&chunk[..read]);
                if kept.len() > ERRORS_TAIL {
                    let overflow = kept.len() - ERRORS_TAIL;
                    kept.drain(..overflow);
                }
            }
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&kept).into_owned()
}

/// The version the agent image runs, asked of the image itself.
///
/// `docker run --rm --network none --entrypoint pi <image> --version`: a container of its own with no
/// network, so the question costs a second and cannot reach anything. The answer is trimmed because
/// `--version` ends its line; what it printed is otherwise passed through untouched so a mismatch's sentence
/// can quote it.
pub fn version_of(docker: &Docker, image: &str) -> Result<String, String> {
    let arguments = [
        "run",
        "--rm",
        "--network",
        "none",
        "--entrypoint",
        "pi",
        image,
        VERSION_ARGUMENT,
    ];
    match docker.run(&arguments) {
        Ok(stdout) => Ok(stdout.trim().to_string()),
        Err(error) => Err(error.to_string()),
    }
}

/// Whether one image carries the delegation extension, asked of the image: `docker run --rm --network none
/// --entrypoint test <image> -d <path>`, whose exit 0 is yes.
///
/// **This is the question the argv depends on, and it is the image's, not a session's.** The host cannot read a
/// container's filesystem, so no fact about the machine answers it; and an image either has the global package
/// [`crate::images::BASE_DOCKERFILE`] installs or it does not, for every session that runs it. Asked once per image per
/// process, by [`crate::backend::docker::DockerBackend`]'s cache, so two projects on two images get two answers and two
/// sessions on one image get one.
///
/// `test` rather than `sh -c`: the argv is the question itself, with nothing to quote, and the image is a Debian whose
/// coreutils carries it (measured in `pi-agent:local` — exit 1 for the absent path — and in an image built from this
/// tree's recipe, which answers 0). A program the image does not have is exit 127, which reads as "absent" here like
/// every other way the probe can fail: "absent" is the safe answer, never a refusal.
pub fn subagents_in(docker: &Docker, image: &str) -> bool {
    docker.succeeds(&[
        "run",
        "--rm",
        "--network",
        "none",
        "--entrypoint",
        "test",
        image,
        "-d",
        SUBAGENTS,
    ])
}

/// Whether the pi an image runs is the one this binary is built for, and the sentence when it is not.
///
/// One function so both arms are testable without a second image: `Ok` carries the version (what the launch
/// line records) and `Err` the sentence the session fails with.
pub fn version_check(image: &str, found: &str) -> Result<String, String> {
    let pinned = crate::pins::pi_version();
    if found == pinned {
        Ok(found.to_string())
    } else {
        Err(version_sentence(image, found, pinned))
    }
}

/// The sentence a session fails with when its image runs another pi.
///
/// Three facts and the fix: which image, which pi it runs, which pi this binary is built for. The row's
/// `status_reason` is where an operator reads it, so it names the image by the tag the session resolved to —
/// `base_image`'s, or the project's own `hs-<project>:<digest>` — and the rebuild it names is that image's, which
/// is a project's recipe where it has one.
pub fn version_sentence(image: &str, found: &str, pinned: &str) -> String {
    format!(
        "the session image {image} runs pi {found}, but this binary is built for pi {pinned}: rebuild that image \
         from this release — the project's own `docker/Dockerfile` where it has one, or the image `base_image` \
         names"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::Status;

    fn session() -> Session {
        Session {
            id: "0123456789abcdef".to_string(),
            project: "holosmith".to_string(),
            model: "claude-sonnet-4.5".to_string(),
            thinking: "high".to_string(),
            worktree: String::new(),
            base_commit: None,
            status: Status::Starting,
            status_reason: None,
            status_fetch: None,
            client_key: None,
            network: false,
            created_at: 1_760_000_000,
            last_active_at: 1_760_000_000,
            stopped_at: None,
            usage_in: 0,
            usage_out: 0,
        }
    }

    fn scratch(label: &str) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("holosmith-agent-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the scratch directory is creatable");
        path
    }

    #[test]
    fn the_agent_directory_is_the_sessions_own_under_the_data_root() {
        assert_eq!(
            home(Path::new("/var/lib/holosmith"), "0123456789abcdef"),
            Path::new("/var/lib/holosmith/sessions/0123456789abcdef/pi-home")
        );
    }

    #[test]
    fn the_template_parses_and_carries_no_secret() {
        // The story's first acceptance line: "seeded from a template with model preferences and no
        // secrets". A template that grew an `apiKey` would put a credential in every session's directory,
        // which item 2 forbids in three places.
        let document: Value = serde_json::from_str(TEMPLATE).expect("the template is JSON");
        let object = document.as_object().expect("the template is an object");
        for key in ["defaultModel", "defaultThinkingLevel"] {
            assert!(object.contains_key(key), "the template has no {key}");
        }
        for forbidden in ["apiKey", "api_key", "key", "token", "secret", "password"] {
            assert!(
                !object.contains_key(forbidden),
                "the template carries {forbidden}"
            );
        }
    }

    #[test]
    fn the_seed_is_the_template_with_the_rows_two_preferences() {
        let document: Value = serde_json::from_str(&seed(&session())).expect("the seed is JSON");
        assert_eq!(document["defaultModel"], "claude-sonnet-4.5");
        assert_eq!(document["defaultThinkingLevel"], "high");
        let template: Value = serde_json::from_str(TEMPLATE).expect("the template is JSON");
        assert_eq!(
            document.as_object().map(|object| object.len()),
            template.as_object().map(|object| object.len()),
            "the seed adds and removes no key: it is the template with two values"
        );
        // The acceptance line for a model string with no `/`: no `defaultProvider`, and no refusal either.
        assert!(
            document.get("defaultProvider").is_none(),
            "a bare model id gained a provider: {document}"
        );
    }

    /// The row with a given model, so a test can say which shape of model string it is about.
    fn session_with_model(model: &str) -> Session {
        Session {
            model: model.to_string(),
            ..session()
        }
    }

    #[test]
    fn a_qualified_model_seeds_the_provider_beside_the_model_it_serves() {
        // A qualified model the form may send, and what a create that named its provider answers: pi reads the two
        // keys and resolves one model instead of guessing among the providers the machine has a key for.
        let document: Value =
            serde_json::from_str(&seed(&session_with_model("opencode-go/claude-haiku-5-5")))
                .expect("the seed is JSON");
        assert_eq!(document["defaultProvider"], "opencode-go");
        assert_eq!(document["defaultModel"], "claude-haiku-5-5");
        assert_eq!(document["defaultThinkingLevel"], "high");
        let template: Value = serde_json::from_str(TEMPLATE).expect("the template is JSON");
        assert_eq!(
            document.as_object().map(|object| object.len()),
            template
                .as_object()
                .map(|object| object.len())
                .map(|len| len + 1),
            "a qualified model is the template with exactly one more key"
        );
    }

    #[test]
    fn the_model_keeps_any_slash_after_the_first() {
        // The split is at the FIRST `/`, because the provider's own model id may hold one.
        let document: Value =
            serde_json::from_str(&seed(&session_with_model("opencode-go/vendor/model-1")))
                .expect("the seed is JSON");
        assert_eq!(document["defaultProvider"], "opencode-go");
        assert_eq!(document["defaultModel"], "vendor/model-1");
    }

    #[test]
    fn a_model_with_an_empty_half_is_a_bare_model() {
        // `/x` and `x/` are strings the create's own model rule allows, and neither half of an empty split is a
        // provider: they must land in the bare arm rather than seed a `defaultProvider` of `""`.
        for model in ["/claude-haiku-5-5", "opencode-go/"] {
            let document: Value =
                serde_json::from_str(&seed(&session_with_model(model))).expect("the seed is JSON");
            assert!(
                document.get("defaultProvider").is_none(),
                "{model} seeded a provider: {document}"
            );
            assert_eq!(document["defaultModel"], model);
        }
    }

    #[test]
    fn a_seed_is_written_once_and_a_second_launch_keeps_the_agents_own_files() {
        let dir = scratch("seed");
        let home = dir.join(HOME);
        let session = session();
        assert_eq!(
            ensure_home(&home, &session).expect("the seed is writable"),
            Created::Seeded
        );
        let settings = std::fs::read_to_string(home.join(SETTINGS)).expect("the seed is there");
        assert!(settings.contains("claude-sonnet-4.5"), "{settings}");
        // What pi itself writes into the directory must survive a resume: it is the agent's state.
        std::fs::write(home.join("auth.json"), "{}").expect("writable");
        std::fs::write(home.join(SETTINGS), "{\"model\":\"kept\"}").expect("writable");
        assert_eq!(
            ensure_home(&home, &session).expect("a second launch is not a failure"),
            Created::AlreadyThere
        );
        assert_eq!(
            std::fs::read_to_string(home.join(SETTINGS)).expect("the seed is there"),
            "{\"model\":\"kept\"}",
            "a seed that already exists is the session's, not this story's"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_launch_line_is_built_from_an_allow_list() {
        // Nothing is scrubbed because nothing can be a secret: the line names the image, the version, whether the
        // image carries the delegation extension, the session, the directory, the command, the model and the thinking
        // level, and no environment.
        let line = launch_line(
            "agent-image:0.1.0",
            "1.2.3",
            true,
            &session(),
            Path::new("/var/lib/holosmith/sessions/0123456789abcdef/pi-home"),
            Path::new("/opt/holosmith/holosmith"),
        );
        for expected in [
            "agent-image:0.1.0",
            "pi 1.2.3",
            "0123456789abcdef",
            "/var/lib/holosmith/sessions/0123456789abcdef/pi-home",
            "claude-sonnet-4.5",
            "high",
            "project trust approved",
            "pi 1.2.3, subagents present",
            "/opt/holosmith/holosmith pty --protocol 1 -- pi --approve --continue -e /usr/local/lib/node_modules/pi-subagents --model claude-sonnet-4.5 --thinking high",
        ] {
            assert!(line.contains(expected), "{expected} is not in {line}");
        }
        // The answer the probe gave is on the line, so an image without the package is a launch that says so rather
        // than one whose argv is quietly shorter.
        let absent = launch_line(
            "agent-image:0.1.0",
            "1.2.3",
            false,
            &session(),
            Path::new("/var/lib/holosmith/sessions/0123456789abcdef/pi-home"),
            Path::new("/opt/holosmith/holosmith"),
        );
        assert!(
            absent.contains("pi 1.2.3, subagents absent"),
            "a launch without the extension does not say so: {absent}"
        );
        assert!(
            absent.contains("-- pi --approve --continue --model claude-sonnet-4.5"),
            "a launch without the extension still passes `-e`: {absent}"
        );
        // The environment is a list of names, not of values: none of the four appears with a value.
        for (name, value) in ENVIRONMENT {
            assert!(
                !line.contains(&format!("{name}={value}")),
                "the launch line carries {name}"
            );
        }
        assert_eq!(
            line.matches('=').count(),
            0,
            "the line has an `=` in it, which is how a variable would look: {line}"
        );
    }

    #[test]
    fn the_pinned_version_is_the_one_the_image_must_run() {
        // Both arms, without a second image and without spelling the pin (which lives in `pins/pi.txt`
        // only — `tests/pin_single_source.rs`): the match is `Ok`, and anything else is the sentence.
        let pinned = crate::pins::pi_version();
        assert_eq!(
            version_check("agent-image:0.1.0", pinned),
            Ok(pinned.to_string())
        );
        let stale = format!("{pinned}-stale");
        let error = version_check("agent-image:0.1.0", &stale)
            .expect_err("a different version is a refusal");
        assert!(error.contains(&stale), "{error}");
        assert!(error.contains(pinned), "{error}");
        assert!(error.contains("agent-image:0.1.0"), "{error}");
    }

    #[test]
    fn the_version_sentence_names_the_image_both_versions_and_the_fix() {
        let sentence = version_sentence("agent-image:0.1.0", "1.2.3", "9.9.9");
        for expected in ["agent-image:0.1.0", "pi 1.2.3", "pi 9.9.9", "rebuild"] {
            assert!(
                sentence.contains(expected),
                "{expected} is not in {sentence}"
            );
        }
    }

    #[test]
    fn a_mismatched_or_missing_pi_is_a_sentence_rather_than_a_panic() {
        // The error path of `version_of` is docker's own words; what this pins is that a failed question
        // answers `Err` and that the caller's sentence can quote it.
        let docker = Docker::new(Some("tcp://127.0.0.1:1".to_string()));
        let error = version_of(&docker, "agent-image:0.1.0")
            .expect_err("a daemon that is not there cannot answer");
        assert!(!error.is_empty(), "the failure says nothing");
    }

    /// A child process that `script`s, with its stdout and stdin on pipes the agent reads and writes.
    ///
    /// Its terminal is recorded for real, because the reader records before it draws: a launch with no recording has
    /// no bytes to fan out to a pane at all, so the scratch recording and the session row it needs are part of the
    /// fixture rather than something each test arranges. The session id is the third answer for the test that pins it.
    fn fake(script: &str) -> (Agent, oneshot::Receiver<Ended>, String) {
        let mut command = std::process::Command::new("sh");
        command.arg("-c").arg(script);
        let (recording, session) = crate::recording::scratch();
        let (agent, exit) =
            Agent::launch(command, &session, recording).expect("the fake agent starts");
        (agent, exit, session)
    }

    #[tokio::test]
    async fn a_pane_that_falls_behind_is_told_what_it_lost_rather_than_given_a_gap() {
        // The rule no reader may break and no pane can escape: the buffer is bounded, and a subscription that is not
        // read loses its oldest chunks. `Lagged` is how a pane learns of it, and the pane's own loop turns that into a
        // close frame — a gap in a terminal's bytes is a screen that is subtly wrong (ADR-0138).
        let stand_in = StandIn::new();
        let mut output = stand_in.terminal().subscribe();
        for index in 0..=PANE_BUFFER {
            stand_in.draw(&[index as u8]).await;
        }
        match output.try_recv() {
            Err(broadcast::error::TryRecvError::Lagged(lost)) => {
                assert_eq!(lost as usize, 1, "one chunk was overwritten, not a screen");
            }
            other => panic!("a slow pane was not told it lagged: {other:?}"),
        }
        // After the lag the subscription continues at the oldest chunk still held — the loss is the first one and
        // nothing else — and the newest is still there for it to read. The seqs are the stand-in's own, counted from
        // one: the second draw is seq 2, and the newest is the last.
        assert_eq!(
            output.try_recv(),
            Ok(Output::Bytes {
                seq: 2,
                bytes: vec![1]
            })
        );
        let mut last = None;
        while let Ok(Output::Bytes { seq, bytes }) = output.try_recv() {
            last = Some((seq, bytes));
        }
        assert_eq!(
            last,
            Some((PANE_BUFFER as i64 + 1, vec![PANE_BUFFER as u8])),
            "the newest chunk was lost to the lag as well"
        );
    }

    #[tokio::test]
    async fn a_panes_bytes_reach_the_terminal_and_its_drawing_reaches_the_pane_in_order() {
        // Both directions over a real process: the write becomes a `TAG_DATA` frame on the helper's stdin (here a
        // shell's `cat`, so the frame's header echoes back too), and what the process prints arrives on the same
        // subscription, in the order it was written.
        let (agent, _exit, _session) = fake("printf 'one'; cat");
        let terminal = Terminal::of(Arc::new(agent));
        let mut output = terminal.subscribe();
        terminal
            .write(b"typed")
            .await
            .expect("the helper's stdin takes a frame");
        let mut drawn: Vec<u8> = Vec::new();
        loop {
            match tokio::time::timeout(READY_TIMEOUT, output.recv())
                .await
                .expect("the terminal answers within the bound")
            {
                Ok(Output::Bytes { bytes, .. }) => {
                    drawn.extend_from_slice(&bytes);
                    if drawn.windows(5).any(|window| window == b"typed") {
                        break;
                    }
                }
                Ok(Output::Ended) => panic!(
                    "the terminal ended before the echo: {}",
                    String::from_utf8_lossy(&drawn)
                ),
                Err(error) => panic!("the subscription failed: {error}"),
            }
        }
        let drawn = String::from_utf8_lossy(&drawn).into_owned();
        assert!(
            drawn.starts_with("one"),
            "the first chunk was replayed: {drawn:?}"
        );
        assert!(
            drawn.ends_with("typed"),
            "the pane's bytes did not arrive last: {drawn:?}"
        );
    }

    #[tokio::test]
    async fn a_terminal_that_ended_says_so_and_refuses_a_pane_s_bytes() {
        // The end is a message in order, and the write afterwards is an error rather than a keystroke lost silently:
        // those two facts are the pane's whole reason to exist as one value (ADR-0138).
        let (agent, _exit, _session) = fake("printf 'drawn'; exit 0");
        let agent = Arc::new(agent);
        let mut output = Terminal::of(Arc::clone(&agent)).subscribe();
        let mut drawn: Vec<u8> = Vec::new();
        loop {
            match tokio::time::timeout(READY_TIMEOUT, output.recv())
                .await
                .expect("the terminal answers within the bound")
            {
                Ok(Output::Bytes { bytes, .. }) => drawn.extend_from_slice(&bytes),
                Ok(Output::Ended) => break,
                Err(error) => panic!("the subscription failed: {error}"),
            }
        }
        assert_eq!(String::from_utf8_lossy(&drawn), "drawn");
        assert!(
            !agent.live(),
            "a stream that ended is a terminal nobody can attach to"
        );
        // And a pane that subscribes now — after the end, which is the race the route cannot close — is told by the
        // signal rather than left waiting on a broadcast that replays nothing.
        let terminal = Terminal::of(Arc::clone(&agent));
        assert!(
            *terminal.end_signal().borrow_and_update(),
            "a terminal that ended must say so to a pane that attached too late"
        );
    }

    #[tokio::test]
    async fn a_pane_that_subscribes_after_the_end_still_sees_it() {
        // What the broadcast cannot do and the signal must: `broadcast::Sender::subscribe` starts at the tail, so a
        // subscription made after `Output::Ended` was published receives nothing — not even the end. A pane that was
        // watching before the end is told by the change, and one that arrives after it reads the current value; both
        // are the end, and a pane that had neither would hold a socket nothing will ever speak on (ADR-0138).
        let stand_in = StandIn::new();
        let terminal = stand_in.terminal();
        let mut watching = terminal.end_signal();
        let mut early = terminal.subscribe();
        assert!(
            !*watching.borrow_and_update(),
            "a terminal that has drawn nothing has not ended"
        );

        stand_in.end();

        tokio::time::timeout(READY_TIMEOUT, watching.changed())
            .await
            .expect("the end reaches a pane that was already watching")
            .expect("the sender is alive");
        assert!(*watching.borrow_and_update());
        assert_eq!(
            early.try_recv(),
            Ok(Output::Ended),
            "a pane attached before the end gets it in order, after its last chunk"
        );

        let mut late = terminal.subscribe();
        assert_eq!(
            late.try_recv(),
            Err(broadcast::error::TryRecvError::Empty),
            "the broadcast replayed the end to a subscriber that arrived after it, which it cannot do"
        );
        assert!(
            *terminal.end_signal().borrow_and_update(),
            "a pane attached after the end is told at once, rather than waiting for a stream that is gone"
        );
    }

    #[tokio::test]
    async fn the_first_bytes_off_the_terminal_are_what_ready_means() {
        // A program that draws is a program that started: no command, no answer to correlate, and the bytes are the
        // terminal's own — here a real cursor-position escape, because a program that has not started its TUI yet
        // draws exactly this much.
        let (agent, _exit, _session) = fake(r"printf '\\033[2Jready'; sleep 1");
        agent
            .first_bytes()
            .await
            .expect("a process that drew is ready");
    }

    #[tokio::test]
    async fn a_process_that_draws_nothing_fails_readiness_instead_of_hanging() {
        // Silence is a failed launch: the session must not stay `starting` for a program that never drew. A process
        // that ended is the same failure by a shorter route, and neither is a hang.
        for script in ["sleep 5", "exit 0"] {
            let (agent, _exit, _session) = fake(script);
            let error = tokio::time::timeout(READY_TIMEOUT, agent.first_bytes())
                .await
                .expect("readiness is bounded by READY_TIMEOUT")
                .expect_err("a process that drew nothing is not ready");
            assert!(
                matches!(error, AgentError::Closed | AgentError::Timeout(_)),
                "{script}: {error}"
            );
        }
    }

    #[tokio::test]
    async fn the_exit_carries_the_code_and_the_last_of_the_terminal() {
        // The terminal's bytes and `docker run`'s stderr are two streams: one is what pi drew (escape sequences and
        // all), the other is the CLI's and the helper's, and the exit report keeps both.
        let (agent, exit, session) =
            fake("printf '\\033[2Jthe screen\\n'; printf 'no such image\\n' >&2; exit 3");
        assert!(format!("{agent:?}").contains(&session));
        let exit = exit.await.expect("the exit is reported");
        assert_eq!(exit.code, 3);
        assert!(exit.terminal.contains("the screen"), "{}", exit.terminal);
        assert!(exit.terminal.contains('\u{1b}'), "{}", exit.terminal);
        assert!(exit.errors.contains("no such image"), "{}", exit.errors);
    }

    #[tokio::test]
    async fn a_frame_is_a_tag_a_length_and_a_body() {
        // The protocol's server half, measured as bytes rather than described: the helper's reader is what consumes
        // this, so the encoding is the thing that has to be right. The fake keeps its stdin, so a frame that was not
        // read yet is still there when it prints.
        let dir = scratch("frame");
        let file = dir.join("frames");
        let (agent, _exit, _session) = fake(&format!("cat > {}", file.display()));
        agent
            .resize(Grid { cols: 80, rows: 24 })
            .await
            .expect("the frame reaches the helper");
        // The bytes are the helper's to read, so the file appears a moment after the write returns: waiting for it is
        // what makes the assertion about the encoding rather than about the scheduler.
        for _ in 0..600 {
            if std::fs::metadata(&file)
                .is_ok_and(|about| about.len() >= (crate::pty::HEADER + 4) as u64)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let written = std::fs::read(&file).expect("the fake wrote what it read");
        assert_eq!(
            written,
            vec![crate::pty::TAG_RESIZE, 0, 0, 0, 4, 0, 24, 0, 80]
        );
        // The tag-1 arm: the body is the bytes themselves, and its length is what the reader reads next.
        agent
            .frame(crate::pty::TAG_DATA, b"hi")
            .await
            .expect("a data frame reaches the helper");
        for _ in 0..600 {
            if std::fs::metadata(&file)
                .is_ok_and(|about| about.len() >= (2 * crate::pty::HEADER + 6) as u64)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let written = std::fs::read(&file).expect("the fake wrote what it read");
        assert_eq!(
            &written[written.len() - (crate::pty::HEADER + 2)..],
            &[crate::pty::TAG_DATA, 0, 0, 0, 2, b'h', b'i']
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The rendered delegation config is pi-subagents' own object: its two keys, bare integers, and nothing else.
    ///
    /// The keys are the extension's spelling (`timeoutMs`, `checkpointBeforeDeadlineMs`) rather than this build's, so
    /// the assertion is over the parsed document and the exact text both — a renamed key is a file the extension
    /// reads as empty, and the text is what an operator finds when they look in the agent directory.
    #[test]
    fn the_subagent_config_is_the_extensions_two_keys_from_the_machines_values() {
        assert_eq!(
            subagent_config(&crate::config::Agent::default()),
            "{\n  \"timeoutMs\": 3600000,\n  \"checkpointBeforeDeadlineMs\": 600000\n}\n",
            "the defaults are the hour and the ten-minute warning"
        );
        let written = crate::config::Agent {
            subagent_timeout_ms: 90_000,
            subagent_checkpoint_ms: 5_000,
        };
        let text = subagent_config(&written);
        let document: Value = serde_json::from_str(&text).expect("the rendered file is JSON");
        assert_eq!(
            document,
            json!({"timeoutMs": 90_000, "checkpointBeforeDeadlineMs": 5_000}),
            "the file a start writes is the two deadlines and nothing else: {text}"
        );
        // The path is pi-subagents' own, resolved under the agent directory: loading the package from `SUBAGENTS`
        // does not move it, which is why a config key can reach it.
        assert_eq!(SUBAGENT_CONFIG, "extensions/subagent/config.json");
    }

    #[test]
    fn the_container_runs_the_helper_and_pi_after_the_terminals_dash_dash() {
        // The launch line's three facts in one value: the helper at the path its mount binds, the frame protocol
        // both ends ship with, and pi's own arguments after the `--` that ends the helper's.
        assert_eq!(
            command(
                Path::new("/opt/holosmith/holosmith"),
                "openai/gpt-5",
                "low",
                true
            ),
            vec![
                "/opt/holosmith/holosmith",
                "pty",
                "--protocol",
                "1",
                "--",
                "pi",
                "--approve",
                "--continue",
                "-e",
                SUBAGENTS,
                "--model",
                "openai/gpt-5",
                "--thinking",
                "low",
            ]
        );
        // An image without the package gets the two fixed words and nothing else: measured in `pi-agent:local`, an
        // `-e` naming a path that is not there is pi **refusing to start**, not a warning, so the words may only be
        // passed to an image that answered yes to `subagents_in`.
        assert_eq!(
            command(
                Path::new("/opt/holosmith/holosmith"),
                "openai/gpt-5",
                "low",
                false
            ),
            vec![
                "/opt/holosmith/holosmith",
                "pty",
                "--protocol",
                "1",
                "--",
                "pi",
                "--approve",
                "--continue",
                "--model",
                "openai/gpt-5",
                "--thinking",
                "low",
            ]
        );
        assert_eq!(
            crate::pty::PROTOCOL,
            1,
            "the command names the protocol as a number, so this is the number it must name"
        );
        assert!(
            ENVIRONMENT
                .iter()
                .any(|(name, value)| *name == "NO_PROXY" && *value == "key-proxy,mcp-proxy"),
            "item 2 §3: provider calls and a session's MCP url must skip the egress proxy"
        );
    }

    /// Every file under `root`, by its path relative to `root`, with its bytes and its mtime: what a test compares
    /// before and after a start, so a file that was added, rewritten or touched each show up.
    fn files_with_mtimes(root: &Path) -> Vec<(String, Vec<u8>, std::time::SystemTime)> {
        fn walk(root: &Path, dir: &Path, into: &mut Vec<(String, Vec<u8>, std::time::SystemTime)>) {
            for entry in std::fs::read_dir(dir).expect("the fixture directory reads") {
                let entry = entry.expect("the fixture entry reads");
                let path = entry.path();
                if path.is_dir() {
                    walk(root, &path, into);
                    continue;
                }
                let name = path
                    .strip_prefix(root)
                    .expect("a fixture path is under the root it came from")
                    .display()
                    .to_string();
                let modified = entry
                    .metadata()
                    .expect("the fixture's metadata reads")
                    .modified()
                    .expect("the fixture's mtime is readable");
                into.push((
                    name,
                    std::fs::read(&path).expect("the fixture file reads"),
                    modified,
                ));
            }
        }
        let mut found = Vec::new();
        walk(root, root, &mut found);
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found
    }

    #[test]
    fn a_pi_home_full_of_conversations_moves_nothing_this_build_names() {
        // Which transcript a resume continues is pi's answer and not this build's: `--continue` is one word, and pi's
        // `continueRecent` takes the newest top-level `*.jsonl` under `<pi-home>/sessions/--work--/` by mtime, so a
        // fork an operator made in the pane is what the next container continues. A delegation's child is never a
        // candidate — its file is one directory down and that directory is not read — and this tree asserting a
        // second spelling of pi's rule is exactly what it avoids. What is asserted here is the half this build owns:
        // a pi-home holding two top-level transcripts, the newer one a fork, and a child's session file below it
        // changes neither the command nor the launch line, and a start leaves every one of pi's bytes where pi put
        // them.
        let empty = scratch("continue-empty");
        let used = scratch("continue-used");
        let transcripts = used.join("sessions/--work--");
        let child = transcripts.join("1111111111111111/2222222222222222/run-0");
        std::fs::create_dir_all(&child).expect("the session directory is creatable");
        let older = transcripts.join("0000000000000000.jsonl");
        let fork = transcripts.join("ffffffffffffffff.jsonl");
        let child_session = child.join("session.jsonl");
        for (path, modified) in [
            (&older, 1_760_000_000_u64),
            (&fork, 1_760_000_100),
            (&child_session, 1_760_000_200),
        ] {
            std::fs::write(path, "{\"type\":\"session\"}\n").expect("the transcript is writable");
            std::fs::File::options()
                .append(true)
                .open(path)
                .expect("the transcript opens")
                .set_times(std::fs::FileTimes::new().set_modified(
                    std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(modified),
                ))
                .expect("the transcript's mtime is settable");
        }
        std::fs::write(used.join(SETTINGS), "{\"model\":\"kept\"}").expect("the seed is writable");

        // The fixture is the shape pi's choice reads: the newest top-level transcript is the fork, and the newest
        // file of the three is the child's, one directory down where pi does not look.
        let newest = [&older, &fork]
            .into_iter()
            .map(|path| {
                (
                    path.clone(),
                    std::fs::metadata(path)
                        .expect("the transcript's metadata reads")
                        .modified()
                        .expect("the transcript's mtime is readable"),
                )
            })
            .max_by_key(|(_, modified)| *modified)
            .expect("the fixture has two transcripts");
        assert_eq!(newest.0, fork, "the fork is not the newest transcript");

        let helper = Path::new("/opt/holosmith/holosmith");
        let line =
            |home: &Path| launch_line("agent-image:0.1.0", "1.2.3", true, &session(), home, helper);
        let named =
            |line: String, home: &Path| line.replace(&home.display().to_string(), "<pi-home>");
        assert_eq!(
            named(line(&used), &used),
            named(line(&empty), &empty),
            "a pi-home holding conversations changes a word of the launch line"
        );
        assert!(
            line(&used)
                .contains(&command(helper, &session().model, &session().thinking, true).join(" ")),
            "the launch line is not the whole command: {}",
            line(&used)
        );

        let before = files_with_mtimes(&used);
        assert_eq!(
            ensure_home(&used, &session()).expect("a resume seeds nothing"),
            Created::AlreadyThere,
            "a start seeded a directory pi has already written into"
        );
        assert_eq!(
            files_with_mtimes(&used),
            before,
            "a start added, rewrote or touched a file of pi's own"
        );
        let _ = std::fs::remove_dir_all(&empty);
        let _ = std::fs::remove_dir_all(&used);
    }
}
