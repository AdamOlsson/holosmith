//! The broker's semantic request/reply types and the Unix-socket framing.
//!
//! A request names a Holosmith operation, never a Docker argv. Each message on the socket is one big-endian
//! `u32` length followed by that many UTF-8 JSON bytes, bounded by [`MAX_FRAME_BYTES`].

use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::container::ResourceSource;

/// The fixed container name of the ephemeral updater: both the broker's launch and the controller's
/// stale-running check name it.
pub const UPDATER_CONTAINER_NAME: &str = "holosmith-updater";

/// The protocol version this build speaks.
pub const PROTOCOL_VERSION: u32 = 1;

/// The largest framed message either side accepts, so a corrupt length cannot allocate without bound.
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// One semantic broker operation.
///
/// Every variant names a Holosmith operation and its semantic inputs. None carries a Docker argument vector, a
/// capability or a privileged flag: the broker composes every container from its policy and shared core values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Operation {
    /// Check that the broker answers.
    Ping,
    /// List containers or networks whose names start with `prefix`.
    List { prefix: String },
    /// Remove the run's own containers and networks whose names start with `prefix`.
    Sweep { prefix: String },
    /// Ensure a machine-owned network exists.
    EnsureNetwork { network: NetworkKind },
    /// Remove a machine-owned network.
    RemoveNetwork { network: NetworkKind },
    /// Validate and create one session's container.
    CreateSession { session: SessionRequest },
    /// Start a prepared session container.
    StartSession { session_id: String },
    /// Resolve, build if needed, and probe a project's session image.
    SessionImage { project: String },
    /// Ask what a running session image build is doing, for the session row's progress sentence.
    ImageProgress { project: String },
    /// Start a prepared session container attached to this connection.
    ///
    /// The reply is [`Outcome::Attached`], followed by framed [`StreamMessage`] values in both directions
    /// until the container exits.
    AttachSession { session_id: String },
    /// Stop a session's container gracefully.
    StopSession { session_id: String },
    /// Force-remove a session's container.
    RemoveSession { session_id: String },
    /// Remove a session's host Docker storage, including content the inner daemon wrote as root-in-userns.
    RemoveSessionStorage { session_id: String },
    /// Measure a session's host Docker storage in kibibytes, including content the inner daemon wrote as
    /// root-in-userns.
    MeasureSessionStorage { session_id: String },
    /// Adopt a session's worktree ownership to the host worktree owner, including root-in-userns-created content.
    AdoptWorktree {
        session_id: String,
        project: String,
        owner_uid: u32,
        owner_gid: u32,
    },
    /// Join a proxy to a session network under its fixed alias.
    AttachProxy {
        session_id: String,
        proxy: ProxyKind,
    },
    /// Detach a proxy from a session network.
    DetachProxy {
        session_id: String,
        proxy: ProxyKind,
    },
    /// Build a project's recipe image into its content-addressed tag.
    BuildProjectImage { project: String, force: bool },
    /// Build one companion recipe image into its content-addressed tag.
    BuildCompanionImage {
        project: String,
        companion: CompanionRequest,
        force: bool,
    },
    /// Create and start one companion container on a session network.
    CreateCompanion {
        session_id: String,
        project: String,
        companion: CompanionRequest,
    },
    /// Stop every companion container belonging to one session.
    StopCompanions { session_id: String },
    /// Force-remove every companion container belonging to one session.
    RemoveCompanions { session_id: String },
    /// Inspect one semantic subject.
    Inspect {
        subject: InspectSubject,
        name: String,
    },
    /// Ask whether one semantic subject exists.
    Exists {
        subject: ExistsSubject,
        name: String,
    },
    /// Measure this machine's container network isolation.
    SelfTest,
    /// Run one Retrospective container to completion and clean up its network/container.
    RunRetrospect,
    /// Remove any leftover Retrospective container/network and detach key-proxy from its network.
    CleanupRetrospect,
    /// Launch the fixed ephemeral updater container; the broker composes every flag, mount and env value.
    LaunchUpdater,
}

/// A session-owned network a request may name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case")]
pub enum NetworkKind {
    /// One session's private `agents_<id>` network.
    Session { session_id: String },
}

/// One of the machine's four session proxy containers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyKind {
    Egress,
    Key,
    Mcp,
    Pinned,
}

impl ProxyKind {
    /// The word a refusal or log line uses.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Egress => "egress",
            Self::Key => "key",
            Self::Mcp => "mcp",
            Self::Pinned => "pinned",
        }
    }
}

/// Whether a requested bind mount is a directory or a file on the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MountSource {
    Directory,
    File,
}

/// One bind mount a caller requests, in semantic rather than Docker form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MountSpec {
    pub host: PathBuf,
    pub at: PathBuf,
    pub read_only: bool,
    pub source: MountSource,
}

/// One session container request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRequest {
    pub session_id: String,
    pub project: String,
    pub model: String,
    pub thinking: String,
    pub helper: PathBuf,
    pub runtime: Option<String>,
    pub devices: Vec<String>,
    pub subagents: bool,
    /// Explicit extra session mounts. The broker derives the six standard session mounts itself and validates every
    /// explicit mount against the same whitelist.
    #[serde(default)]
    pub mounts: Vec<MountSpec>,
    /// Configured host Pi resource sources, mounted read-write under the session's agent directory.
    #[serde(default)]
    pub resources: Vec<ResourceSource>,
}

/// One companion declaration request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompanionRequest {
    pub name: String,
    pub dockerfile: String,
    pub runtime: Option<String>,
    #[serde(default)]
    pub devices: Vec<String>,
    #[serde(default)]
    pub mounts: Vec<MountSpec>,
}

/// Which semantic subject an inspect request asks about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InspectSubject {
    Container,
    ImageLabels,
    NetworkGateway,
}

/// Which semantic subject an exists request asks about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExistsSubject {
    Container,
    Image,
    ContainerRunning,
}

/// One request envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    pub operation: Operation,
}

/// What one request answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    Pong,
    Ok,
    Names {
        names: Vec<String>,
    },
    Removed {
        count: usize,
    },
    Created {
        name: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        unattached_devices: Vec<String>,
    },
    Started {
        name: String,
    },
    Attached {
        name: String,
    },
    SessionImage {
        image: String,
        pi_version: String,
        subagents: bool,
    },
    SelfTest {
        result: SelfTestOutcome,
        #[serde(default)]
        diagnostics: Vec<SelfTestDiagnostic>,
    },
    ImageProgress {
        note: Option<String>,
    },
    Stopped {
        stopped: bool,
    },
    StorageSize {
        kib: u64,
    },
    ContainerState {
        exists: bool,
        running: bool,
    },
    Exists {
        exists: bool,
    },
    Labels {
        labels: BTreeMap<String, String>,
    },
    Gateway {
        address: Option<String>,
    },
    Joined {
        joined: bool,
    },
    Built {
        sentence: String,
        images: Vec<String>,
    },
    Retrospect {
        exit_code: i32,
        /// Bounded tail of the container's output/stderr for a runtime error sentence.
        #[serde(default)]
        diagnostics: String,
    },
    Refused {
        code: String,
        sentence: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fetch: Option<String>,
    },
}

/// One self-test verdict, as the broker measures it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SelfTestOutcome {
    Passed,
    Failed { sentence: String },
    Unknown { sentence: String },
}

/// One diagnostic line the self-test produced, for the caller's own log stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelfTestDiagnostic {
    pub level: SelfTestLevel,
    pub message: String,
}

/// How serious one self-test diagnostic is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelfTestLevel {
    Debug,
    Warn,
}

/// One message on an attached session's framed stream.
///
/// Both directions use the same framing: the client sends [`Self::Input`] bytes, which are written verbatim
/// to the container's stdin (the pty helper's own frame protocol), and the broker sends [`Self::Output`],
/// [`Self::Error`] and finally [`Self::Exited`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StreamMessage {
    Input { bytes: Vec<u8> },
    Output { bytes: Vec<u8> },
    Error { bytes: Vec<u8> },
    Exited { code: i32 },
}

/// One reply envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    pub id: u64,
    pub outcome: Outcome,
}

impl Reply {
    /// A successful reply carrying no payload.
    pub fn pong(id: u64) -> Self {
        Self {
            id,
            outcome: Outcome::Pong,
        }
    }

    /// A successful reply carrying no payload.
    pub fn ok(id: u64) -> Self {
        Self {
            id,
            outcome: Outcome::Ok,
        }
    }

    /// A refusal reply with its stable code and sentence.
    pub fn refused(id: u64, code: impl Into<String>, sentence: impl Into<String>) -> Self {
        Self::refused_with_fetch(id, code, sentence, None)
    }

    /// A refusal reply carrying the pinned-fetch class when an image build classified one.
    pub fn refused_with_fetch(
        id: u64,
        code: impl Into<String>,
        sentence: impl Into<String>,
        fetch: Option<String>,
    ) -> Self {
        Self {
            id,
            outcome: Outcome::Refused {
                code: code.into(),
                sentence: sentence.into(),
                fetch,
            },
        }
    }
}

/// Why one framed message could not be read or written.
#[derive(Debug)]
pub enum FrameError {
    /// The frame's length exceeds [`MAX_FRAME_BYTES`].
    Oversize { length: usize, limit: usize },
    /// A stream ended inside the header or the payload.
    Truncated(&'static str),
    /// The underlying stream failed.
    Io(io::Error),
    /// The payload was not the expected JSON shape.
    Json(serde_json::Error),
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Oversize { length, limit } => {
                write!(
                    f,
                    "frame length {length} exceeds the limit of {limit} bytes"
                )
            }
            Self::Truncated(part) => write!(f, "the frame stream ended inside its {part}"),
            Self::Io(error) => write!(f, "the frame stream failed: {error}"),
            Self::Json(error) => write!(f, "the frame payload is not valid JSON: {error}"),
        }
    }
}

impl std::error::Error for FrameError {}

impl From<io::Error> for FrameError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for FrameError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

/// Write one framed JSON message.
pub fn write_frame<W: Write, T: Serialize>(output: &mut W, message: &T) -> Result<(), FrameError> {
    let payload = serde_json::to_vec(message)?;
    if payload.len() > MAX_FRAME_BYTES {
        return Err(FrameError::Oversize {
            length: payload.len(),
            limit: MAX_FRAME_BYTES,
        });
    }
    let length = u32::try_from(payload.len()).map_err(|_| FrameError::Oversize {
        length: payload.len(),
        limit: MAX_FRAME_BYTES,
    })?;
    output.write_all(&length.to_be_bytes())?;
    output.write_all(&payload)?;
    Ok(())
}

/// Read one framed JSON message, or `None` at a clean end of stream before the length header.
pub fn read_frame<R: Read, T: DeserializeOwned>(input: &mut R) -> Result<Option<T>, FrameError> {
    let mut length_bytes = [0u8; 4];
    if !first_byte(input, &mut length_bytes[..1])? {
        return Ok(None);
    }
    if let Err(error) = input.read_exact(&mut length_bytes[1..]) {
        return if error.kind() == io::ErrorKind::UnexpectedEof {
            Err(FrameError::Truncated("length"))
        } else {
            Err(FrameError::Io(error))
        };
    }
    let length = u32::from_be_bytes(length_bytes) as usize;
    if length > MAX_FRAME_BYTES {
        return Err(FrameError::Oversize {
            length,
            limit: MAX_FRAME_BYTES,
        });
    }
    let mut payload = vec![0u8; length];
    if let Err(error) = input.read_exact(&mut payload) {
        return if error.kind() == io::ErrorKind::UnexpectedEof {
            Err(FrameError::Truncated("payload"))
        } else {
            Err(FrameError::Io(error))
        };
    }
    Ok(Some(serde_json::from_slice(&payload)?))
}

fn first_byte(input: &mut impl Read, byte: &mut [u8]) -> Result<bool, FrameError> {
    loop {
        match input.read(byte) {
            Ok(0) => return Ok(false),
            Ok(_) => return Ok(true),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(FrameError::Io(error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_round_trips_through_one_framed_message() {
        let request = Request {
            id: 7,
            operation: Operation::List {
                prefix: "smoke_s_".to_string(),
            },
        };
        let mut bytes = Vec::new();
        write_frame(&mut bytes, &request).expect("a request serialises");
        let mut input = bytes.as_slice();
        let read: Request = read_frame(&mut input)
            .expect("the frame reads")
            .expect("one message is present");
        assert_eq!(read, request);
        assert_eq!(
            read_frame::<_, Request>(&mut input).expect("the clean end"),
            None
        );
    }

    #[test]
    fn a_reply_carries_its_id_and_either_a_value_or_a_refusal() {
        for reply in [
            Reply::pong(1),
            Reply {
                id: 2,
                outcome: Outcome::Names {
                    names: vec!["s_a".to_string(), "s_b".to_string()],
                },
            },
            Reply {
                id: 3,
                outcome: Outcome::Removed { count: 4 },
            },
            Reply::refused(4, "unknown_session", "there is no session named x"),
        ] {
            let mut bytes = Vec::new();
            write_frame(&mut bytes, &reply).expect("a reply serialises");
            let mut input = bytes.as_slice();
            let read: Reply = read_frame(&mut input)
                .expect("the frame reads")
                .expect("one message is present");
            assert_eq!(read, reply);
        }
    }

    #[test]
    fn the_wire_format_is_a_big_endian_length_then_json() {
        let mut bytes = Vec::new();
        write_frame(
            &mut bytes,
            &Request {
                id: 1,
                operation: Operation::Ping,
            },
        )
        .expect("writes");
        let payload = br#"{"id":1,"operation":{"kind":"ping"}}"#;
        assert_eq!(&bytes[..4], &(payload.len() as u32).to_be_bytes());
        assert_eq!(&bytes[4..], payload);
    }

    #[test]
    fn an_oversized_frame_is_refused_before_it_is_allocated_or_written() {
        let length = ((MAX_FRAME_BYTES as u32) + 1).to_be_bytes();
        let mut input = length.as_slice();
        let error = read_frame::<_, Request>(&mut input).expect_err("over the limit");
        assert!(matches!(error, FrameError::Oversize { .. }), "{error}");
    }

    #[test]
    fn a_truncated_header_or_payload_and_bad_json_are_distinct_errors() {
        let mut header = [0u8, 0, 0].as_slice();
        let error = read_frame::<_, Request>(&mut header).expect_err("three length bytes");
        assert!(matches!(error, FrameError::Truncated("length")), "{error}");

        let mut payload = [0u8, 0, 0, 4, b'{', b'o'].as_slice();
        let error = read_frame::<_, Request>(&mut payload).expect_err("two of four bytes");
        assert!(matches!(error, FrameError::Truncated("payload")), "{error}");

        let mut bad = Vec::new();
        write_frame(&mut bad, &serde_json::json!({"id": 1})).expect("writes");
        let mut input = bad.as_slice();
        let error = read_frame::<_, Request>(&mut input).expect_err("not a request");
        assert!(matches!(error, FrameError::Json(_)), "{error}");
    }

    #[test]
    fn an_empty_stream_is_a_clean_end() {
        let mut input = [].as_slice();
        assert_eq!(
            read_frame::<_, Request>(&mut input).expect("no message"),
            None
        );
    }

    fn sample_session() -> SessionRequest {
        SessionRequest {
            session_id: "0123456789abcdef".to_string(),
            project: "holosmith".to_string(),
            model: "claude-sonnet-4.5".to_string(),
            thinking: "high".to_string(),
            helper: PathBuf::from("/usr/local/bin/holosmith"),
            runtime: Some("runc".to_string()),
            devices: vec!["esp32".to_string()],
            subagents: true,
            mounts: vec![MountSpec {
                host: PathBuf::from("/data/extra"),
                at: PathBuf::from("/data/extra"),
                read_only: true,
                source: MountSource::Directory,
            }],
            resources: Vec::new(),
        }
    }

    #[test]
    fn every_semantic_request_round_trips_without_an_argv() {
        let companion = CompanionRequest {
            name: "firecracker".to_string(),
            dockerfile: "docker/firecracker.Dockerfile".to_string(),
            runtime: Some("sysbox".to_string()),
            devices: vec!["esp32".to_string()],
            mounts: Vec::new(),
        };
        let operations = vec![
            Operation::Ping,
            Operation::List {
                prefix: "smoke_".to_string(),
            },
            Operation::Sweep {
                prefix: "smoke_".to_string(),
            },
            Operation::EnsureNetwork {
                network: NetworkKind::Session {
                    session_id: "0123456789abcdef".to_string(),
                },
            },
            Operation::RemoveNetwork {
                network: NetworkKind::Session {
                    session_id: "0123456789abcdef".to_string(),
                },
            },
            Operation::CreateSession {
                session: sample_session(),
            },
            Operation::SessionImage {
                project: "holosmith".to_string(),
            },
            Operation::ImageProgress {
                project: "holosmith".to_string(),
            },
            Operation::StartSession {
                session_id: "0123456789abcdef".to_string(),
            },
            Operation::StopSession {
                session_id: "0123456789abcdef".to_string(),
            },
            Operation::RemoveSession {
                session_id: "0123456789abcdef".to_string(),
            },
            Operation::RemoveSessionStorage {
                session_id: "0123456789abcdef".to_string(),
            },
            Operation::MeasureSessionStorage {
                session_id: "0123456789abcdef".to_string(),
            },
            Operation::AdoptWorktree {
                session_id: "0123456789abcdef".to_string(),
                project: "holosmith".to_string(),
                owner_uid: 1000,
                owner_gid: 1000,
            },
            Operation::AttachProxy {
                session_id: "0123456789abcdef".to_string(),
                proxy: ProxyKind::Egress,
            },
            Operation::DetachProxy {
                session_id: "0123456789abcdef".to_string(),
                proxy: ProxyKind::Mcp,
            },
            Operation::BuildProjectImage {
                project: "holosmith".to_string(),
                force: false,
            },
            Operation::BuildCompanionImage {
                project: "holosmith".to_string(),
                companion: companion.clone(),
                force: true,
            },
            Operation::CreateCompanion {
                session_id: "0123456789abcdef".to_string(),
                project: "holosmith".to_string(),
                companion,
            },
            Operation::StopCompanions {
                session_id: "0123456789abcdef".to_string(),
            },
            Operation::RemoveCompanions {
                session_id: "0123456789abcdef".to_string(),
            },
            Operation::Inspect {
                subject: InspectSubject::NetworkGateway,
                name: "bridge".to_string(),
            },
            Operation::Exists {
                subject: ExistsSubject::Image,
                name: "holosmith-base:0.1.0".to_string(),
            },
            Operation::RunRetrospect,
            Operation::CleanupRetrospect,
            Operation::LaunchUpdater,
        ];
        for operation in operations {
            let request = Request { id: 9, operation };
            let json = serde_json::to_string(&request).expect("serialises");
            assert!(!json.contains("argv"), "an argv leaked: {json}");
            assert!(!json.contains("privileged"), "a raw flag leaked: {json}");
            let read: Request = serde_json::from_str(&json).expect("reads back");
            assert_eq!(read, request);
        }
    }

    #[test]
    fn every_outcome_round_trips_and_refusals_carry_a_code_and_sentence() {
        let outcomes = vec![
            Outcome::Pong,
            Outcome::Ok,
            Outcome::Names {
                names: vec!["s_a".to_string()],
            },
            Outcome::Removed { count: 1 },
            Outcome::Created {
                name: "s_a".to_string(),
                unattached_devices: vec!["esp32".to_string()],
            },
            Outcome::Started {
                name: "s_a".to_string(),
            },
            Outcome::Attached {
                name: "s_a".to_string(),
            },
            Outcome::SessionImage {
                image: "holosmith-base:test".to_string(),
                pi_version: "0.1.0".to_string(),
                subagents: true,
            },
            Outcome::ImageProgress {
                note: Some("building hs-a:abc".to_string()),
            },
            Outcome::SelfTest {
                result: SelfTestOutcome::Failed {
                    sentence: "a proxy answered".to_string(),
                },
                diagnostics: vec![SelfTestDiagnostic {
                    level: SelfTestLevel::Warn,
                    message: "a warning".to_string(),
                }],
            },
            Outcome::Stopped { stopped: true },
            Outcome::StorageSize { kib: 12345 },
            Outcome::ContainerState {
                exists: true,
                running: true,
            },
            Outcome::Exists { exists: false },
            Outcome::Labels {
                labels: BTreeMap::from([("k".to_string(), "v".to_string())]),
            },
            Outcome::Gateway {
                address: Some("172.17.0.1".to_string()),
            },
            Outcome::Joined { joined: true },
            Outcome::Built {
                sentence: "built hs-a:abc".to_string(),
                images: vec!["hs-a:abc".to_string()],
            },
            Outcome::Retrospect {
                exit_code: 0,
                diagnostics: "done".to_string(),
            },
            Outcome::Refused {
                code: "unknown_runtime".to_string(),
                sentence: "no runtime named x".to_string(),
                fetch: Some("pi".to_string()),
            },
        ];
        for outcome in outcomes {
            let reply = Reply { id: 3, outcome };
            let json = serde_json::to_string(&reply).expect("serialises");
            let read: Reply = serde_json::from_str(&json).expect("reads back");
            assert_eq!(read, reply);
        }
        let refused = Reply::refused(4, "unknown_mount", "outside the machine roots");
        match refused.outcome {
            Outcome::Refused { code, sentence, .. } => {
                assert_eq!(code, "unknown_mount");
                assert_eq!(sentence, "outside the machine roots");
            }
            other => panic!("not a refusal: {other:?}"),
        }
    }

    #[test]
    fn storage_measurement_uses_its_own_wire_tags() {
        let request = Request {
            id: 1,
            operation: Operation::MeasureSessionStorage {
                session_id: "0123456789abcdef".to_string(),
            },
        };
        assert_eq!(
            serde_json::to_string(&request).expect("serialises"),
            r#"{"id":1,"operation":{"kind":"measure_session_storage","session_id":"0123456789abcdef"}}"#
        );
        let reply = Reply {
            id: 2,
            outcome: Outcome::StorageSize { kib: 12345 },
        };
        assert_eq!(
            serde_json::to_string(&reply).expect("serialises"),
            r#"{"id":2,"outcome":{"outcome":"storage_size","kib":12345}}"#
        );
    }

    #[test]
    fn the_updater_launch_is_fieldless_and_carries_no_argv_or_mount() {
        let request = Request {
            id: 1,
            operation: Operation::LaunchUpdater,
        };
        let json = serde_json::to_string(&request).expect("serialises");
        assert_eq!(json, r#"{"id":1,"operation":{"kind":"launch_updater"}}"#);
        for forbidden in ["argv", "mount", "flag", "env", "socket"] {
            assert!(!json.contains(forbidden), "{forbidden} leaked: {json}");
        }
        let read: Request = serde_json::from_str(&json).expect("reads back");
        assert_eq!(read, request);
        assert_eq!(UPDATER_CONTAINER_NAME, "holosmith-updater");
    }

    #[test]
    fn created_outcome_reports_unattached_devices_only_when_present() {
        let plain = Reply {
            id: 1,
            outcome: Outcome::Created {
                name: "s_a".to_string(),
                unattached_devices: Vec::new(),
            },
        };
        let json = serde_json::to_string(&plain).expect("serialises");
        assert_eq!(
            json,
            r#"{"id":1,"outcome":{"outcome":"created","name":"s_a"}}"#
        );
        let read: Reply = serde_json::from_str(&json).expect("reads back");
        assert_eq!(read, plain);

        let fallback = Reply {
            id: 2,
            outcome: Outcome::Created {
                name: "s_b".to_string(),
                unattached_devices: vec!["esp32".to_string(), "camera".to_string()],
            },
        };
        let json = serde_json::to_string(&fallback).expect("serialises");
        assert_eq!(
            json,
            r#"{"id":2,"outcome":{"outcome":"created","name":"s_b","unattached_devices":["esp32","camera"]}}"#
        );
        let read: Reply = serde_json::from_str(&json).expect("reads back");
        assert_eq!(read, fallback);

        let defaulted: Reply =
            serde_json::from_str(r#"{"id":3,"outcome":{"outcome":"created","name":"s_c"}}"#)
                .expect("unattached_devices defaults");
        assert_eq!(
            defaulted.outcome,
            Outcome::Created {
                name: "s_c".to_string(),
                unattached_devices: Vec::new(),
            }
        );
    }

    #[test]
    fn retrospect_operations_and_outcome_use_their_fixed_wire_tags() {
        let run = Request {
            id: 1,
            operation: Operation::RunRetrospect,
        };
        assert_eq!(
            serde_json::to_string(&run).expect("serialises"),
            r#"{"id":1,"operation":{"kind":"run_retrospect"}}"#
        );
        let cleanup = Request {
            id: 2,
            operation: Operation::CleanupRetrospect,
        };
        assert_eq!(
            serde_json::to_string(&cleanup).expect("serialises"),
            r#"{"id":2,"operation":{"kind":"cleanup_retrospect"}}"#
        );
        let reply = Reply {
            id: 3,
            outcome: Outcome::Retrospect {
                exit_code: 4,
                diagnostics: "last line".to_string(),
            },
        };
        assert_eq!(
            serde_json::to_string(&reply).expect("serialises"),
            r#"{"id":3,"outcome":{"outcome":"retrospect","exit_code":4,"diagnostics":"last line"}}"#
        );
        let defaulted: Reply =
            serde_json::from_str(r#"{"id":4,"outcome":{"outcome":"retrospect","exit_code":0}}"#)
                .expect("diagnostics defaults");
        assert_eq!(
            defaulted.outcome,
            Outcome::Retrospect {
                exit_code: 0,
                diagnostics: String::new(),
            }
        );
    }
}
