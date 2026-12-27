//! The config file: one typed value, loaded once, validated strictly (ADR-0006).
//!
//! Defaults < file < CLI overrides. The controller applies its `--port` and `--data-dir` to the value
//! [`Config::load`] returns ([`Config::apply_overrides`]) and re-checks what they can break.

mod duration;
mod problem;
pub mod project;
mod render;
mod schema;

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use toml_edit::Document;

pub use duration::Duration;
pub use problem::Problems;
pub use render::{RenderError, Resolved, render, render_show, resolved};

// Re-exported for the project file reader.
pub(crate) use problem::{Position, Problem};

use crate::device::{DeviceBinding, DeviceName};
use crate::dictation::DictationGpu;
use crate::runtime::{Backend, RuntimeName};

/// The repository root the deployment fixes: config, data and projects live under it.
pub const ROOT: &str = "/var/lib/holosmith";

/// The config file's name inside [`ROOT`]: the one file in an install a person edits.
pub const CONFIG_FILE: &str = "config.toml";

/// The **data root**'s name inside the root: the database, the sessions, the secrets and the backups.
pub const DATA_DIR: &str = "data";

/// The projects root's name inside the root: the repositories sessions are created against.
pub const PROJECTS_DIR: &str = "projects";

/// The admin socket's directory, inside the data root.
///
/// The controller creates it when it binds (`drain::listen`), so nothing else manages it.
pub const RUN_DIR: &str = "run";

/// The reserved machine name meaning "the machine whose page this is".
pub const LOCAL: &str = "local";

/// The longest host name a registry row or machine name may take: DNS's label limit.
pub const MAX_HOST_NAME: usize = 63;

/// Why `name` is not a valid host name for a registry row, or `None` when it is.
pub fn host_name_problem(name: &str) -> Option<String> {
    if name == LOCAL {
        return Some(format!(
            "`name` must not be {LOCAL:?}: that is the name this machine's own sessions are reached by"
        ));
    }
    host_shape_problem(name, "name")
}

/// Why `name` is not a valid machine name, or `None` when it is.
pub fn machine_name_problem(name: &str) -> Option<String> {
    if name == LOCAL {
        return None;
    }
    host_shape_problem(name, "machine_name")
}

fn host_shape_problem(name: &str, field: &str) -> Option<String> {
    if name.is_empty() {
        return Some(format!("`{field}` must not be empty"));
    }
    if name.len() > MAX_HOST_NAME {
        return Some(format!(
            "`{field}` must be at most {MAX_HOST_NAME} characters, because it is one path segment"
        ));
    }
    let bytes = name.as_bytes();
    let bad = !bytes
        .iter()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-');
    if bad || bytes[0] == b'-' || bytes[bytes.len() - 1] == b'-' {
        return Some(format!(
            "`{field}` must be lowercase letters, digits and `-`, not beginning or ending with `-`"
        ));
    }
    None
}

/// `/var/lib/holosmith`: the fixed root the deployment names.
///
/// Compose mounts the same absolute host path into the containers because the broker passes session paths to the
/// host Docker daemon.
pub fn default_root() -> PathBuf {
    PathBuf::from(ROOT)
}

/// `/var/lib/holosmith/config.toml`: the file every verb reads when `--config` names none.
pub fn config_path() -> PathBuf {
    default_root().join(CONFIG_FILE)
}

/// `<data root>/run`: the admin socket's directory, which the controller creates when it binds.
pub fn admin_dir(data_root: &Path) -> PathBuf {
    data_root.join(RUN_DIR)
}

/// The names a machine's own loopback listener answers on, in the spelling an origin writes them.
///
/// Three spellings of one listener, which is why the control origin check accepts all of them: an
/// operator who bookmarks `http://127.0.0.1:8080` is on the page a config naming
/// `http://localhost:8080` describes, and the difference is a name rather than an origin. It is
/// deliberately not `http::guard::IMPLICIT_HOSTS`, which holds the first two and not `[::1]`: an
/// `Origin` of `http://[::1]:8080` is accepted here, while `Host: [::1]` stays a `bad_host` until
/// the machine lists it in `allowed_hosts`, because the two checks answer two questions.
const LOOPBACK_HOSTS: [&str; 3] = ["localhost", "127.0.0.1", "[::1]"];

/// An origin for the `Origin` and `Host` checks: scheme and authority, nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Origin(String);

impl Origin {
    /// Parse `http(s)://host[:port]`. A path, query or fragment is refused: an origin is
    /// compared with the browser's `Origin` header, which never carries one.
    pub fn parse(text: &str) -> Result<Self, String> {
        let authority = text
            .strip_prefix("http://")
            .or_else(|| text.strip_prefix("https://"))
            .ok_or_else(|| format!("must start with http:// or https://, not {text:?}"))?;
        if authority.is_empty() {
            return Err(format!("must name a host after the scheme, not {text:?}"));
        }
        if authority.contains(['/', '?', '#']) {
            return Err(format!(
                "must not have a path, query or fragment, not {text:?}"
            ));
        }
        if authority.contains(char::is_whitespace) {
            return Err(format!("must not contain whitespace, not {text:?}"));
        }
        Ok(Self(text.to_string()))
    }

    /// The origin as the config file spells it: scheme, host and port.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The same scheme and host on another port. `--port` moves the control listener and the
    /// control origin together, so the browser's `Origin` header keeps matching the address
    /// the operator was told to open. A port that is the scheme's default is left out, because
    /// a browser never sends `:80` or `:443` in `Origin` and compares the two as text.
    /// An origin with no scheme, which [`Self::parse`] refuses, is returned unchanged rather
    /// than guessed at.
    pub fn with_port(&self, port: u16) -> Self {
        let Some(parts) = self.parts() else {
            return self.clone();
        };
        if default_port(parts.scheme) == Some(port) {
            Self(format!("{}://{}", parts.scheme, parts.host))
        } else {
            Self(format!("{}://{}:{port}", parts.scheme, parts.host))
        }
    }

    /// The port this origin means: the one it names, or the scheme's own default when it names none.
    ///
    /// `None` for text that is not an origin at all, which [`Self::parse`] already refuses and a deserialised value
    /// may still be — and for a port that is not a number (`:abc`, `:99999`), which is the one answer a caller must
    /// be able to tell apart from "no port": the port rule refuses the first and accepts the second.
    pub fn port(&self) -> Option<u16> {
        let parts = self.parts()?;
        match parts.port {
            Some(digits) => digits.parse().ok(),
            None => default_port(parts.scheme),
        }
    }

    /// The other loopback spellings of this origin: the same scheme and port under each name in
    /// `LOOPBACK_HOSTS` but its own. Empty for every other host.
    ///
    /// A browser sends the origin it read, so a page opened at `http://127.0.0.1:8080` sends an
    /// `Origin` no config spelling `http://localhost:8080` matches as text. Only a loopback host
    /// has that second spelling: a real domain is one name, and inventing another would widen the
    /// check to an origin the operator never configured.
    ///
    /// The port is rendered through [`Self::with_port`] rather than copied from the text, so a
    /// config that spells the scheme's own port (`http://localhost:80`, which [`Self::parse`]
    /// allows) yields the aliases a browser actually sends instead of two origins nobody can be at.
    /// An origin whose port is not a number gains no alias: there is no port to fold.
    pub fn loopback_aliases(&self) -> Vec<Self> {
        let Some(parts) = self.parts() else {
            return Vec::new();
        };
        if !LOOPBACK_HOSTS
            .iter()
            .any(|name| parts.host.eq_ignore_ascii_case(name))
        {
            return Vec::new();
        }
        let Some(port) = self.port() else {
            return Vec::new();
        };
        LOOPBACK_HOSTS
            .iter()
            .filter(|name| !parts.host.eq_ignore_ascii_case(name))
            .map(|name| Self(format!("{}://{name}", parts.scheme)).with_port(port))
            .collect()
    }

    /// The authority without its port — the host alone, an IPv6 literal still bracketed.
    ///
    /// the host predicate reads it: the registry cares which *host* a row names, and the port is another
    /// sentence with its own rule.
    pub fn host(&self) -> Option<&str> {
        Some(self.parts()?.host)
    }

    /// The text's three pieces, split by the one rule all three readers share.
    ///
    /// One function rather than three, because a bracketed IPv6 literal may itself contain colons — so only the
    /// brackets delimit its host — and the three copies this replaces had already drifted: `with_port` fabricated
    /// `http://[::1:8080` from an unterminated literal while `host` and `port` answered `None`. The port comes back
    /// as the **digits**, unparsed, so a caller can tell "no port named" from "a port that is not one".
    fn parts(&self) -> Option<Parts<'_>> {
        let (scheme, authority) = self.0.split_once("://")?;
        let (host, rest) = match authority.strip_prefix('[') {
            Some(rest) => {
                let (literal, after) = rest.split_once(']')?;
                // Sliced out of `authority` rather than reassembled, so the brackets are written once.
                (&authority[..literal.len() + 2], after)
            }
            None => match authority.rsplit_once(':') {
                Some((host, _)) => (host, &authority[host.len()..]),
                None => (authority, ""),
            },
        };
        if host.is_empty() {
            return None;
        }
        let port = match rest {
            "" => None,
            rest => Some(rest.strip_prefix(':')?),
        };
        Some(Parts { scheme, host, port })
    }
}

/// [`Origin`]'s three pieces: the scheme, the host (an IPv6 literal still bracketed) and the port's digits, if any.
struct Parts<'a> {
    scheme: &'a str,
    host: &'a str,
    port: Option<&'a str>,
}

/// The port a browser leaves out of `Origin` for this scheme, if it is one of the two we serve.
///
/// `pub(crate)` because the port rule asks the same question of a registry row's URL, and a second 80/443 table
/// is the kind of copy that drifts.
pub fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" => Some(80),
        "https" => Some(443),
        _ => None,
    }
}

/// `[merge]`: which branches a session may be merged into (item 12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Merge {
    pub targets: Vec<String>,
}

impl Default for Merge {
    fn default() -> Self {
        Self {
            targets: vec!["main".to_string(), "master".to_string()],
        }
    }
}

/// `[publish]`: which remotes a session branch may be pushed to; empty disables it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Publish {
    pub remotes: Vec<String>,
}

/// `[egress]`: the domains the egress proxy lets a session reach.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Egress {
    pub allow: Vec<String>,
}

/// `[agent]`: how the agent process a session runs is configured.
///
/// Two deadlines for the delegation extension the base image carries, rendered into the session's agent directory on
/// every start (`agent::subagent_config`). They are Holosmith's rather than the machine's pi directory's: a session's
/// container has its own agent directory and no user-level pi configuration at all, so a value that lived on the host
/// would be a value no session has. Both are milliseconds with the unit in the key's **name** and a bare number in the
/// rendered file, which is pi-subagents' own shape.
///
/// `subagent_timeout_ms` is the run-level deadline a launch defaults to when the launch names none, and
/// `subagent_checkpoint_ms` is how long before that deadline the child is asked to checkpoint and stop. Nothing here
/// validates either, and neither is a switch: the extension enforces its own bound — a `checkpointBeforeDeadlineMs`
/// that is not a positive integer no larger than 2147483647 is refused — and a refused key fails the extension's own
/// load, so what a session pays for a bad value is the delegation tool rather than a short deadline. The rendered file
/// is inert on an image that holds no extension.
///
/// `skill_dirs` and `prompt_dirs` are the host directories mounted read-write into every session as that session's
/// pi skill sources and prompt-template sources (ADR-0215). They are paths the host daemon resolves; the controller
/// and broker never require them to exist, `--mount` fails a create when one is missing, and empty lists are the
/// ordinary case for a machine that carries no host resources.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Agent {
    pub subagent_timeout_ms: u64,
    pub subagent_checkpoint_ms: u64,
    pub skill_dirs: Vec<PathBuf>,
    pub prompt_dirs: Vec<PathBuf>,
}

impl Default for Agent {
    /// An hour to finish a delegated piece of work, and ten minutes' warning before that deadline — the values
    /// pi-subagents documents for a long run, and the pair a session's own orchestration is measured with.
    fn default() -> Self {
        Self {
            subagent_timeout_ms: 3_600_000,
            subagent_checkpoint_ms: 600_000,
            skill_dirs: Vec::new(),
            prompt_dirs: Vec::new(),
        }
    }
}

/// `[linear]`: how much of Linear a session's agent is configured with.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Linear {
    pub mcp: LinearMcp,
}

/// Which of Linear's MCP endpoints a session's agent is pointed at, if any.
///
/// `off` is the default because it is what every release before this one did — a machine that stored a tool key still
/// configured nothing — and an operator who wants Linear to answer a prompt says so. `readonly` is the endpoint with
/// Linear's read tools and no create or update, where the key's own permission in the workspace is the other half of
/// what a session can do there; `write` is the full one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinearMcp {
    #[default]
    Off,
    ReadOnly,
    Write,
}

impl LinearMcp {
    /// Every mode and the word the file (and the endpoint) spells it with, in one table: the word that parses and the
    /// word a refusal sentence prints cannot drift, and a fourth mode is one line here.
    const WORDS: [(Self, &'static str); 3] = [
        (Self::Off, "off"),
        (Self::ReadOnly, "readonly"),
        (Self::Write, "write"),
    ];

    /// The mode a config file names, if it names one.
    pub fn parse(text: &str) -> Option<Self> {
        Self::WORDS
            .iter()
            .find(|(_, word)| *word == text)
            .map(|(mcp, _)| *mcp)
    }

    /// Whether this mode configures a session's agent with Linear at all.
    ///
    /// One answer with two readers, and the reason both read it: `mcpproxy::client_config` writes a session's
    /// `mcp.json` for a mode that configures one and removes it for a mode that does not, and
    /// `BrokerBackend::apply_mcp_proxy` joins the MCP proxy to the session's network by the same word. A file naming a
    /// proxy that was not joined, or a join no file configures, is the drift a second spelling would allow (ADR-0157).
    pub fn configures(self) -> bool {
        !matches!(self, Self::Off)
    }

    /// The word the config file spells this mode with.
    pub fn as_str(self) -> &'static str {
        Self::WORDS
            .iter()
            .find(|(mcp, _)| *mcp == self)
            .map(|(_, word)| *word)
            .expect("every mode has a word in WORDS")
    }
}

/// `[dictation]`: whether the session screen offers dictation and which worker it asks for.
///
/// Three keys and no more: `enabled` turns the feature on at all, `language` is `"auto"` or a lowercase
/// two-letter Whisper code, and `gpu` chooses the CPU worker or an AMD GPU overlay. The model itself is an
/// operator-provided file under the data root (`Config::dictation_model_path`), not a config key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Dictation {
    pub enabled: bool,
    pub language: String,
    pub gpu: DictationGpu,
}

impl Default for Dictation {
    fn default() -> Self {
        Self {
            enabled: false,
            language: "en".to_string(),
            gpu: DictationGpu::Off,
        }
    }
}

/// The machine's settings, resolved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    /// The backend the controller runs unless `--backend` names another one for this run.
    /// A machine setting rather than a flag because a dev instance should not have to remember
    /// one on every start, and `docker` because the stub is opt-in (ADR-0001).
    pub backend: Backend,
    pub control_listen: SocketAddr,
    pub control_origin: Origin,
    pub allowed_hosts: Vec<String>,
    pub owner: Option<String>,
    /// What this machine calls itself (spec item 4).
    ///
    /// One consumer, one value: `/api/health`'s `machine_name`, so a page can label its own row. The default is
    /// [`LOCAL`], the reserved word that means *the machine whose page this is* (see `set_machine_name`).
    pub machine_name: String,
    pub data_root: PathBuf,
    pub projects_root: PathBuf,
    /// The image Holosmith owns and a project extends: what a session runs when its project carries no recipe of
    /// its own, the base a project's own recipe builds on (`projectimage::resolve`).
    ///
    /// The default names the image this binary expects: `holosmith-base:<this binary's version>` — from
    /// [`crate::version::base_image`], which is the one place that name is spelled. A machine may point it at an
    /// image built by hand (`pi-agent:local`), which is how a development machine and the gate run a session in an
    /// image the broker did not build. This repository's own toolchain is not a key either: it is the recipe at
    /// `docker/Dockerfile` in this project, which a session's image is resolved from (`projectimage`).
    pub base_image: String,
    /// Machine-owned logical runtime catalogue: `[runtimes]` maps a logical name to a host Docker runtime.
    ///
    /// The built-in default is `runc = "runc"`, so a project that names no runtime still resolves to `runc`.
    pub runtimes: BTreeMap<RuntimeName, String>,
    /// Machine-owned device catalogue: `[devices]` maps a logical device name to an approved host device path,
    /// optional group id, and optional projects allow-list.
    pub devices: BTreeMap<DeviceName, DeviceBinding>,
    /// What one session's container may use (spec item 6's resource limits): whole CPUs,
    /// mebibytes of memory, and a process count. Three integers because a config value has no decimal
    /// and Docker's `--cpus` accepts the integer form; the defaults are `docs/config.md`'s three `container_*` keys.
    pub container_cpus: u32,
    pub container_memory_mb: u64,
    pub container_pids: u64,
    pub docker_host: Option<String>,
    pub network_default: bool,
    pub max_live_sessions: u32,
    pub project_backup: bool,
    pub idle_stop_min: u64,
    pub min_free_gb: u64,
    /// The per-session disk soft cap, in whole GB (spec item 14): a session whose worktree plus its inner Docker
    /// storage (`<data>/sessions/<id>/docker`, counted only when present) grows past this is stopped with reason
    /// `disk_quota`, and `0` is the off switch (no watchdog, no `du`). A worktree's size includes everything under
    /// it — `target/` and `node_modules/` as much as `src/` — so a large Rust project should raise it rather than
    /// rebuild from scratch on every resume; caches are per session by design (D2), which is why one session's build
    /// tree and its inner Docker storage are its own to answer for (ADR-0197, ADR-0205).
    ///
    /// The default is 40 rather than the spec's 10: ADR-0107 raised it to 20 when one Rust session's `target/`
    /// measured 9.2 GB after `cargo build --locked`, `cargo clippy --all-targets` and `cargo test --no-run`, and
    /// 9.6 GB after both musl release builds (ADR-0105, ADR-0106), and ADR-0206 raised it to 40 after a BuildKit
    /// Sysbox full-gate session measured 9.39 GiB of worktree plus 15.90 GiB of inner Docker storage, 25.29 GiB
    /// together — so 40 leaves 14.71 GiB of headroom over the ordinary command set through the next configuration.
    /// Stopping the sessions that build rather than the one that hoards is not the watchdog this key exists to be.
    pub session_disk_soft_gb: u64,
    /// The machine build cache's size cap, in whole GiB; `0` switches the cache off.
    ///
    /// The host-owned BuildKit layer cache lives under `<data>/cache/buildkit` and is shared read-only with Sysbox
    /// sessions (ADR-0209). Generic base layers are machine-scoped; project-recipe layers are scoped to one project,
    /// and no session writes the shared cache. It sits outside `session_disk_soft_gb`: the broker enforces this cap
    /// under the machine build lock after host builds, evicting project scopes first and the base scope only when it
    /// alone exceeds the cap. `0` means no host build cache directories, mounts, environment or build flags.
    pub machine_build_cache_gb: u64,
    pub stopped_ttl_days: u64,
    pub merge: Merge,
    pub publish: Publish,
    pub egress: Egress,
    pub agent: Agent,
    pub linear: Linear,
    pub dictation: Dictation,
}

impl Default for Config {
    fn default() -> Self {
        let root = default_root();
        Self {
            backend: Backend::default(),
            control_listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 8080)),
            control_origin: Origin("http://localhost:8080".to_string()),
            allowed_hosts: Vec::new(),
            owner: None,
            machine_name: LOCAL.to_string(),
            data_root: root.join(DATA_DIR),
            projects_root: root.join(PROJECTS_DIR),
            base_image: crate::version::base_image(),
            runtimes: BTreeMap::from([(
                RuntimeName::parse(crate::runtime::DEFAULT_RUNTIME)
                    .expect("the built-in runtime name is valid"),
                crate::runtime::DEFAULT_RUNTIME.to_string(),
            )]),
            devices: BTreeMap::new(),
            container_cpus: 2,
            container_memory_mb: 4096,
            container_pids: 512,
            docker_host: None,
            network_default: false,
            max_live_sessions: 3,
            project_backup: false,
            idle_stop_min: 30,
            min_free_gb: 20,
            session_disk_soft_gb: 40,
            machine_build_cache_gb: 10,
            stopped_ttl_days: 7,
            merge: Merge::default(),
            publish: Publish::default(),
            egress: Egress::default(),
            agent: Agent::default(),
            linear: Linear::default(),
            dictation: Dictation::default(),
        }
    }
}

impl Config {
    /// Read and validate the file named by `--config`, or the default path when there is
    /// no such argument. A missing default is the built-in defaults; a missing file the
    /// operator named is an error, because running on defaults would hide the typo.
    pub fn load(named: Option<PathBuf>) -> Result<LoadedConfig, LoadError> {
        let named = ConfigPath::resolve(named);
        match fs::read_to_string(&named.path) {
            Ok(text) => match validate_text(&named.path, &text) {
                Ok(config) => Ok(LoadedConfig {
                    config,
                    source: ConfigSource::File,
                    path: named.path,
                }),
                Err(problems) => Err(LoadError::Invalid(problems)),
            },
            Err(error) if error.kind() == ErrorKind::NotFound => match named.origin {
                PathOrigin::Explicit => Err(LoadError::Missing(named.path)),
                PathOrigin::Default => Ok(LoadedConfig::defaults(named.path)),
            },
            Err(error) => Err(LoadError::Io {
                path: named.path,
                source: error,
            }),
        }
    }

    /// `<data_root>/secrets/keys.toml`: the key proxy's file, mode 0600. Never read here.
    pub fn secrets_path(&self) -> PathBuf {
        self.data_root.join("secrets").join("keys.toml")
    }

    /// `<data_root>/dictation/model.bin`: the operator-provided dictation model file.
    pub fn dictation_model_path(&self) -> PathBuf {
        crate::dictation::model_path(&self.data_root)
    }

    /// Apply the CLI overrides to the loaded value (ADR-0006: defaults < file < CLI).
    ///
    /// `--port` moves the control listener and the control origin's port, keeping its scheme
    /// and host. `--data-dir` replaces the data root. Neither creates a directory: a later
    /// change owns the data root.
    ///
    /// `--port 0` is the one case where the origin cannot be written here: the port is the
    /// kernel's to pick, so the controller re-derives the origin from the bound port after `bind`.
    pub fn apply_overrides(&mut self, overrides: &Overrides) {
        if let Some(port) = overrides.port {
            self.control_listen.set_port(port);
            self.control_origin = self.control_origin.with_port(port);
        }
        if let Some(data_root) = &overrides.data_root {
            self.data_root = data_root.clone();
        }
    }

    /// What an override broke, in the config pass's own words: `key: message`, one line each.
    ///
    /// Every rule is re-checked with the function the semantic pass calls, so a `--data-dir` the
    /// file itself must not name is reported exactly as the file would be. The CLI is held to the
    /// file's standard (ADR-0006).
    pub fn override_problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        problems.extend(
            root_problems(self, "")
                .into_iter()
                .map(|(key, message)| format!("{key}: {message}")),
        );
        problems
    }
}

/// The CLI values applied to the loaded config, after the file and before anything runs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Overrides {
    /// `--port`: the control listener's port, and the control origin's.
    pub port: Option<u16>,
    /// `--data-dir`: the data root for this run, replacing the file's.
    pub data_root: Option<PathBuf>,
}

/// Where the path to read came from, which decides whether a missing file is an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathOrigin {
    Explicit,
    Default,
}

/// The path to read, and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigPath {
    pub path: PathBuf,
    pub origin: PathOrigin,
}

impl ConfigPath {
    /// `--config PATH`, or `/var/lib/holosmith/config.toml`.
    pub fn resolve(named: Option<PathBuf>) -> Self {
        match named {
            Some(path) => Self {
                path,
                origin: PathOrigin::Explicit,
            },
            None => Self {
                path: config_path(),
                origin: PathOrigin::Default,
            },
        }
    }
}

/// Whether the resolved config came from a file or from the built-in defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigSource {
    File,
    Defaults,
}

impl ConfigSource {
    /// The word `config show` prints on its second line.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Defaults => "defaults",
        }
    }
}

/// The config that is actually in force, and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedConfig {
    pub config: Config,
    pub source: ConfigSource,
    /// The path that was read, or the path that was found to hold nothing.
    pub path: PathBuf,
}

impl LoadedConfig {
    /// The built-in defaults, as if the file at `path` were missing.
    pub fn defaults(path: impl Into<PathBuf>) -> Self {
        Self {
            config: Config::default(),
            source: ConfigSource::Defaults,
            path: path.into(),
        }
    }

    /// The line the controller logs: the file it read, or the path it found nothing at.
    pub fn describe(&self) -> String {
        match self.source {
            ConfigSource::File => self.path.display().to_string(),
            ConfigSource::Defaults => format!("none at {}, using defaults", self.path.display()),
        }
    }
}

/// Why no config was produced.
#[derive(Debug)]
pub enum LoadError {
    /// The file the operator named is not there.
    Missing(PathBuf),
    /// The file is there but cannot be read.
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The file was read and has problems.
    Invalid(Problems),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing(path) => write!(f, "no such file: {}", path.display()),
            Self::Io { path, source } => {
                write!(f, "cannot read {}: {source}", path.display())?;
                // A root invocation is refused before it gets this far ([`crate::identity::root_refusal`]), so a
                // refusal on this read means the file belongs to a different account — and a bare `permission denied`
                // leaves an operator with nowhere to go. Taking another account's file back is a privileged `chown`,
                // which is not a `holosmith` invocation, so naming one here is no tension with that refusal.
                if source.kind() == ErrorKind::PermissionDenied {
                    write!(
                        f,
                        " — this file belongs to another account: every verb runs as you (ADR-0088), so make it \
                         yours with `sudo chown $(id -u):$(id -g) {}` rather than running as its owner",
                        path.display()
                    )?;
                }
                Ok(())
            }
            Self::Invalid(problems) => write!(f, "{problems}"),
        }
    }
}

/// Validate `text` as the config file at `path`, collecting every problem at once.
///
/// Three passes over one parsed document (ADR-0006): the schema walk finds unknown keys
/// and wrong shapes, the tolerant build reads what the walk accepted, and the semantic
/// pass checks what no type can express. A document that does not parse has no key tree,
/// so a syntax error or a duplicate key is the one problem reported.
pub fn validate_text(path: &Path, text: &str) -> Result<Config, Problems> {
    let document = match Document::parse(text) {
        Ok(document) => document,
        Err(error) => {
            let position = error
                .span()
                .map(|span| Position::at_offset(text, span.start));
            let problem = Problem::new(position, None, error.message().to_string());
            return Err(Problems::new(path, vec![problem]));
        }
    };

    let mut problems = Vec::new();
    let mut config = Config::default();
    schema::walk(text, &document, &mut problems);
    let applied = schema::build(text, &document, &mut config, &mut problems);

    // The consistency belt: the walk has already reported every unknown key and every wrong
    // shape, so this fires only when a `KeySpec` row is more permissive than the field it
    // feeds — a `Kind::String` row over an integer field, say. It is a type check, not a
    // value check: `Origin` is `#[serde(transparent)]`, so serde would accept
    // `control_origin = "ftp://x"`, which `Origin::parse` refuses. The misdirected-setter guarantee is the separate
    // `every_documented_key_is_read_into_its_field` test. A failure is reported, never
    // swallowed.
    if problems.is_empty() {
        let deserializer = toml_edit::de::Deserializer::from(document.clone());
        if let Err(error) = Config::deserialize(deserializer) {
            let position = error
                .span()
                .map(|span| Position::at_offset(text, span.start));
            problems.push(Problem::new(
                position,
                None,
                format!("the schema walk accepted a key the typed config refuses: {error}"),
            ));
        }
    }

    problems.extend(semantic_problems(&config, &applied, &document, text));
    if problems.is_empty() {
        Ok(config)
    } else {
        Err(Problems::new(path, problems))
    }
}

/// The rules a type cannot express, all of them, each at the key that broke one.
///
/// `applied` holds the keys this document actually set, so a rule that compares two keys
/// can say so when one of them comes from the built-in defaults instead.
fn semantic_problems(
    config: &Config,
    applied: &HashSet<&'static str>,
    document: &Document<&str>,
    text: &str,
) -> Vec<Problem> {
    let mut problems = Vec::new();

    let roots_note = default_note(applied, ["data_root", "projects_root"]);
    for (key, message) in root_problems(config, &roots_note) {
        report(&mut problems, document, text, key, message);
    }

    if let Some(docker_host) = &config.docker_host
        && !["unix://", "tcp://", "ssh://"]
            .iter()
            .any(|scheme| docker_host.starts_with(scheme))
    {
        report(
            &mut problems,
            document,
            text,
            "docker_host",
            format!("must start with unix://, tcp:// or ssh://, not {docker_host:?}"),
        );
    }
    if let Some(owner) = &config.owner {
        if owner.trim().is_empty() {
            report(&mut problems, document, text, "owner", "must not be empty");
        } else if owner.contains(char::is_whitespace) {
            report(
                &mut problems,
                document,
                text,
                "owner",
                "must not contain whitespace: it is a Tailscale login name",
            );
        }
    }

    if config.max_live_sessions < 1 {
        report(
            &mut problems,
            document,
            text,
            "max_live_sessions",
            "must be at least 1",
        );
    }
    if config.stopped_ttl_days < 1 {
        report(
            &mut problems,
            document,
            text,
            "stopped_ttl_days",
            "must be at least 1",
        );
    }
    for name in &config.allowed_hosts {
        if !is_host_name(name) {
            report(
                &mut problems,
                document,
                text,
                "allowed_hosts",
                format!(
                    "{name:?} must be a bare host name or [IPv6] literal: letters, digits, \
                     dot, dash and underscore only, no scheme, path or port"
                ),
            );
        }
    }
    check_duplicates(
        &mut problems,
        document,
        text,
        "allowed_hosts",
        &config.allowed_hosts,
    );

    for name in &config.merge.targets {
        if !is_ref_name(name) {
            report(
                &mut problems,
                document,
                text,
                "merge.targets",
                format!(
                    "{name:?} must be a plain branch name: no whitespace or control \
                     characters, no \"..\", no \"@{{\", not \"@\", no leading \"-\", none of \
                     ~^:?*[\\, no trailing \"/\" or \".\", no empty component, none beginning \
                     with \".\" and none ending in \".lock\""
                ),
            );
        }
    }
    check_duplicates(
        &mut problems,
        document,
        text,
        "merge.targets",
        &config.merge.targets,
    );

    for name in &config.publish.remotes {
        if !is_remote_name(name) {
            report(
                &mut problems,
                document,
                text,
                "publish.remotes",
                format!(
                    "{name:?} must be a remote name: letters, digits, dot, underscore and \
                     dash, not starting with \"-\""
                ),
            );
        }
    }
    check_duplicates(
        &mut problems,
        document,
        text,
        "publish.remotes",
        &config.publish.remotes,
    );

    for name in &config.egress.allow {
        if let Some(message) = domain_problem(name) {
            report(
                &mut problems,
                document,
                text,
                "egress.allow",
                format!("{name:?} {message}"),
            );
        }
    }
    check_duplicates(
        &mut problems,
        document,
        text,
        "egress.allow",
        &config.egress.allow,
    );

    let mut resource_paths: HashSet<PathBuf> = HashSet::new();
    for (key, dirs) in [
        ("agent.skill_dirs", config.agent.skill_dirs.as_slice()),
        ("agent.prompt_dirs", config.agent.prompt_dirs.as_slice()),
    ] {
        for dir in dirs {
            if let Some(message) = resource_path_problem(dir) {
                report(
                    &mut problems,
                    document,
                    text,
                    key,
                    format!("{dir:?} {message}"),
                );
                continue;
            }
            if !resource_paths.insert(dir.clone()) {
                report(
                    &mut problems,
                    document,
                    text,
                    key,
                    format!("{:?} is listed twice", dir.to_string_lossy()),
                );
            }
        }
    }

    problems
}

/// Why a configured Pi resource directory is not a usable source, or `None` when it is.
///
/// A resource source is a host path the broker hands to the Docker daemon and never reads itself: the rule checks
/// the spelling only — absolute, and no `.` or `..` component (ADR-0215).
fn resource_path_problem(path: &Path) -> Option<&'static str> {
    if !path.is_absolute() {
        return Some("must be an absolute path");
    }
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir | Component::CurDir))
        || path
            .to_string_lossy()
            .split('/')
            .any(|segment| segment == "." || segment == "..")
    {
        return Some("must not contain `.` or `..` components");
    }
    None
}

/// What the two roots broke: both must be absolute, and neither may contain the other, because
/// deleting data must never touch a repository.
///
/// One implementation, called by the config pass and by the `--data-dir` override, so a data
/// root the file must not name is not accepted from the command line either. `note` says when
/// one of the compared values is a built-in default.
fn root_problems(config: &Config, note: &str) -> Vec<(&'static str, String)> {
    let mut problems = Vec::new();
    if !config.data_root.is_absolute() {
        problems.push(("data_root", "must be an absolute path".to_string()));
    }
    if !config.projects_root.is_absolute() {
        problems.push(("projects_root", "must be an absolute path".to_string()));
    }
    // Compare the folded spelling of both roots: `Path::starts_with` is component-wise, so
    // without folding a `..` either hides a nested root or invents a nested one.
    let data_root = normalized(&config.data_root);
    let projects_root = normalized(&config.projects_root);
    if data_root == projects_root {
        problems.push((
            "projects_root",
            format!(
                "must differ from data_root{note}: deleting data must never touch a repository"
            ),
        ));
    } else if projects_root.starts_with(&data_root) {
        problems.push((
            "projects_root",
            format!(
                "must not be inside data_root{note}: deleting data must never touch a repository"
            ),
        ));
    } else if data_root.starts_with(&projects_root) {
        problems.push((
            "data_root",
            format!(
                "must not be inside projects_root{note}: deleting data must never touch a \
                 repository"
            ),
        ));
    }
    problems
}

fn report(
    problems: &mut Vec<Problem>,
    document: &Document<&str>,
    text: &str,
    path: &str,
    message: impl Into<String>,
) {
    let position = schema::key_position(document, text, path);
    problems.push(Problem::new(position, Some(path.to_string()), message));
}

/// Report the first value a list holds twice, if there is one.
fn check_duplicates(
    problems: &mut Vec<Problem>,
    document: &Document<&str>,
    text: &str,
    path: &str,
    values: &[String],
) {
    let mut seen = HashSet::new();
    for value in values {
        if !seen.insert(value.as_str()) {
            report(
                problems,
                document,
                text,
                path,
                format!("{value:?} is listed twice"),
            );
            return;
        }
    }
}

/// ` (data_root is the built-in default)` for each of the two keys a rule compares that the
/// document did not set.
///
/// A rule that compares two resolved values still has to fire — two roots naming one directory
/// collide whoever set the root — but a message that reads as if the file wrote both values sends
/// the operator looking in the wrong place.
fn default_note(applied: &HashSet<&'static str>, keys: [&str; 2]) -> String {
    let unset: Vec<String> = keys
        .iter()
        .filter(|key| !applied.contains(*key))
        .map(|key| format!("{key} is the built-in default"))
        .collect();
    if unset.is_empty() {
        String::new()
    } else {
        format!(" ({})", unset.join("; "))
    }
}

/// `path` with every `.` and `..` folded away lexically, so two spellings of one place
/// compare equal.
///
/// A `..` that would climb above the start is kept: a relative path must not turn into an
/// absolute one. Symlinks are not resolved — that needs the filesystem, and a config file is
/// validated whether or not the directories it names exist yet.
fn normalized(path: &Path) -> PathBuf {
    let mut folded = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                if !folded.pop() {
                    folded.push(component);
                }
            }
            component => folded.push(component),
        }
    }
    folded
}

/// A host name or bracketed IPv6 literal as the `Host` allow-list spells it: no scheme, no
/// path, no port. A browser sends `Host: [::1]:8080`, so the literal needs its brackets and
/// `allowed_hosts` must be able to hold one.
fn is_host_name(name: &str) -> bool {
    if let Some(literal) = name
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    {
        return literal.parse::<Ipv6Addr>().is_ok();
    }
    !name.is_empty()
        && name.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '.' | '_')
        })
}

/// A branch name `merge` may write, kept conservative on purpose (item 12).
///
/// `pub(crate)`: a publish's `branch` names a ref too, and this is the machine's one alphabet for
/// "a name git will accept as a branch" — a second predicate would be a second answer to that question
/// (ADR-0063's import-not-copy rule, which is why `changes::basis` is `pub(crate)` for the merge).
pub fn is_ref_name(name: &str) -> bool {
    !name.is_empty()
        && name != "@"
        && !name.starts_with('-')
        && !name.ends_with('/')
        && !name.ends_with('.')
        && !name.contains("..")
        && !name.contains("@{")
        && !name.chars().any(|character| {
            character.is_whitespace()
                || character.is_control()
                || matches!(character, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
        })
        // Git's **component** rules, which the checks above do not reach: no empty component (so `a//b` and a
        // leading `/` are out), no component beginning with `.`, and none ending in `.lock`. measured
        // them: `git push` refuses `refs/heads/a.lock`, `.hidden` and `a/.b` with `fatal: invalid refspec`
        // before it contacts a remote, and `git check-ref-format` refuses exactly those.
        && !name
            .split('/')
            .any(|component| component.is_empty() || component.starts_with('.') || component.ends_with(".lock"))
}

/// A remote name `publish` may push to (item 12).
fn is_remote_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-')
        })
}

/// Why a domain may not go in the egress allow-list, if it may not (item 2).
fn domain_problem(name: &str) -> Option<&'static str> {
    if name.chars().any(|character| character.is_ascii_uppercase()) {
        return Some("must be lowercase");
    }
    let bare = !name.is_empty()
        && name.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '.' | '_')
        });
    if bare {
        None
    } else {
        Some("must be a bare domain with no scheme, path, port or wildcard")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStringExt;

    /// The path every problem line is prefixed with in these tests.
    fn test_path() -> &'static Path {
        Path::new("config.toml")
    }

    /// One file that sets every documented key to a value that is not the default.
    const EVERY_KEY: &str = r#"
backend = "stub"
control_listen = "127.0.0.1:9000"
control_origin = "https://control.example:8443"
allowed_hosts = ["control.example", "other.example"]
owner = "me@example.com"
machine_name = "workshop"
data_root = "/var/lib/holosmith/data"
projects_root = "/var/lib/holosmith/projects"
base_image = "pi-agent:local"
container_cpus = 3
container_memory_mb = 2048
container_pids = 256
docker_host = "unix:///run/user/1000/docker.sock"
network_default = true
max_live_sessions = 4
project_backup = true
idle_stop_min = 15
min_free_gb = 5
session_disk_soft_gb = 2
machine_build_cache_gb = 2
stopped_ttl_days = 3

[merge]
targets = ["develop"]

[publish]
remotes = ["origin"]

[egress]
allow = ["crates.io"]

[agent]
subagent_timeout_ms = 1000
subagent_checkpoint_ms = 500

[linear]
mcp = "readonly"

[dictation]
enabled = true
language = "auto"
gpu = "vulkan"
"#;

    fn parse(text: &str) -> Result<Config, Problems> {
        validate_text(test_path(), text)
    }

    fn problems_of(text: &str) -> String {
        parse(text)
            .expect_err("the config is expected to be invalid")
            .to_string()
    }

    fn socket(text: &str) -> SocketAddr {
        text.parse().expect("a literal socket address")
    }

    /// The deployment's two defaults, spelled the way a config file spells a path: the rules below compare a
    /// key the file set against a key it did not, and the one it did not is the fixed root's.
    fn default_data_root() -> String {
        default_root().join(DATA_DIR).display().to_string()
    }

    fn default_projects_root() -> String {
        default_root().join(PROJECTS_DIR).display().to_string()
    }

    fn settings() -> Config {
        parse(EVERY_KEY).expect("EVERY_KEY is a valid config")
    }

    #[test]
    fn an_empty_file_is_the_built_in_defaults() {
        assert_eq!(
            parse("").expect("an empty file is valid"),
            Config::default()
        );
        let dictation = Config::default().dictation;
        assert_eq!(dictation, Dictation::default());
        assert!(!dictation.enabled);
        assert_eq!(dictation.language, "en");
        assert_eq!(dictation.gpu, DictationGpu::Off);
    }

    /// the one key: what this machine calls itself in a notification's payload.
    ///
    /// Three arms — the default is the reserved word `local`, a registry-shaped name is accepted, and a name a
    /// registry row could not take is refused with a sentence about the key the operator typed. The alphabet is
    /// `hosts::name_problem`'s, because the payload's `host` becomes a registry name one hop later.
    #[test]
    fn the_machine_name_is_local_by_default_and_a_registry_name_otherwise() {
        assert_eq!(Config::default().machine_name, LOCAL);
        // `EVERY_KEY` names the non-default value, so the setter is exercised by `settings()` too.
        assert_eq!(settings().machine_name, "workshop");
        for (text, wanted) in [
            (
                "machine_name = \"Work Shop\"\n",
                "machine_name: `machine_name` must be lowercase letters, digits and `-`, \
                 not beginning or ending with `-`",
            ),
            (
                "machine_name = \"\"\n",
                "machine_name: `machine_name` must not be empty",
            ),
            (
                "machine_name = \"-workshop\"\n",
                "machine_name: `machine_name` must be lowercase letters, digits and `-`, \
                 not beginning or ending with `-`",
            ),
        ] {
            let problem = problems_of(text);
            assert!(problem.contains(wanted), "{text:?} answered {problem:?}");
        }
    }

    #[test]
    fn a_partial_file_fills_in_the_defaults() {
        let config = parse("machine_name = \"workshop\"\n").expect("one key is a valid file");
        assert_eq!(config.machine_name, "workshop");
        assert_eq!(config.control_listen, Config::default().control_listen);
        assert_eq!(config.merge, Config::default().merge);
    }

    #[test]
    fn every_documented_key_is_read_into_its_field() {
        let config = settings();
        assert_eq!(config.backend, Backend::Stub);
        assert_eq!(config.control_listen, socket("127.0.0.1:9000"));
        assert_eq!(
            config.control_origin,
            Origin::parse("https://control.example:8443").expect("a literal origin")
        );
        assert_eq!(config.allowed_hosts, ["control.example", "other.example"]);
        assert_eq!(config.owner.as_deref(), Some("me@example.com"));
        assert_eq!(config.data_root, Path::new("/var/lib/holosmith/data"));
        assert_eq!(
            config.projects_root,
            Path::new("/var/lib/holosmith/projects")
        );
        assert_eq!(config.base_image, "pi-agent:local");
        assert_eq!(config.container_cpus, 3);
        assert_eq!(config.container_memory_mb, 2048);
        assert_eq!(config.container_pids, 256);
        assert_eq!(
            config.docker_host.as_deref(),
            Some("unix:///run/user/1000/docker.sock")
        );
        assert!(config.network_default);
        assert_eq!(config.max_live_sessions, 4);
        assert!(config.project_backup);
        assert_eq!(config.idle_stop_min, 15);
        assert_eq!(config.min_free_gb, 5);
        assert_eq!(config.session_disk_soft_gb, 2);
        assert_eq!(config.machine_build_cache_gb, 2);
        assert_eq!(config.stopped_ttl_days, 3);
        assert_eq!(config.merge.targets, ["develop"]);
        assert_eq!(config.publish.remotes, ["origin"]);
        assert_eq!(config.egress.allow, ["crates.io"]);
        assert_eq!(config.agent.subagent_timeout_ms, 1000);
        assert_eq!(config.agent.subagent_checkpoint_ms, 500);
        assert_eq!(config.linear.mcp, LinearMcp::ReadOnly);
        assert!(config.dictation.enabled);
        assert_eq!(config.dictation.language, "auto");
        assert_eq!(config.dictation.gpu, DictationGpu::Vulkan);
    }

    /// `[linear] mcp` is one of three words, `off` unless the file says otherwise, and an unknown word is refused
    /// naming the three — an enum with a string's spelling, so the one key table can check its shape too.
    #[test]
    fn the_linear_mcp_word_is_off_by_default_and_one_of_three() {
        assert_eq!(Config::default().linear.mcp, LinearMcp::Off);
        // `EVERY_KEY` names the non-default value, so the setter is exercised by `settings()` too.
        assert_eq!(settings().linear.mcp, LinearMcp::ReadOnly);
        for (word, wanted) in [
            ("off", LinearMcp::Off),
            ("readonly", LinearMcp::ReadOnly),
            ("write", LinearMcp::Write),
        ] {
            let config = parse(&format!("[linear]\nmcp = \"{word}\"\n"))
                .expect("every word in the table is a valid file");
            assert_eq!(config.linear.mcp, wanted);
            assert_eq!(config.linear.mcp.as_str(), word);
        }
        let problem = problems_of("[linear]\nmcp = \"read\"\n");
        for expected in ["linear.mcp", "off", "readonly", "write"] {
            assert!(problem.contains(expected), "{problem}");
        }
    }

    /// `configures` is the one word a session's `mcp.json` and the MCP proxy's join both read, so `off` is the only
    /// false: a mode that answered false here and wrote a file would be a server a session cannot reach, and one that
    /// answered true for `off` would join a proxy no session is configured to call (ADR-0157).
    #[test]
    fn only_off_configures_no_session_with_linear() {
        assert!(!LinearMcp::Off.configures());
        for mode in [LinearMcp::ReadOnly, LinearMcp::Write] {
            assert!(mode.configures(), "{} configures a session", mode.as_str());
        }
        // The word and the predicate are one table's, so a fourth mode added to `WORDS` and not to this test is a
        // fixture that no longer covers the enum.
        for (mode, word) in LinearMcp::WORDS {
            assert_eq!(mode.configures(), word != "off", "{word}");
        }
    }

    /// `[dictation] gpu` is one of three words, `off` unless the file says otherwise, and each maps to the
    /// worker backend its name reports.
    #[test]
    fn the_dictation_gpu_word_is_off_by_default_and_one_of_three() {
        assert_eq!(Config::default().dictation.gpu, DictationGpu::Off);
        // `EVERY_KEY` names the non-default value, so the setter is exercised by `settings()` too.
        assert_eq!(settings().dictation.gpu, DictationGpu::Vulkan);
        for (word, wanted, backend) in [
            (
                "off",
                DictationGpu::Off,
                crate::dictation::DictationBackend::Cpu,
            ),
            (
                "vulkan",
                DictationGpu::Vulkan,
                crate::dictation::DictationBackend::Vulkan,
            ),
            (
                "rocm",
                DictationGpu::Rocm,
                crate::dictation::DictationBackend::Rocm,
            ),
        ] {
            let config = parse(&format!("[dictation]\ngpu = \"{word}\"\n"))
                .expect("every word in the table is a valid file");
            assert_eq!(config.dictation.gpu, wanted);
            assert_eq!(wanted.as_str(), word);
            assert_eq!(DictationGpu::parse(word), Some(wanted));
            assert_eq!(wanted.backend(), backend);
        }
        let problem = problems_of("[dictation]\ngpu = \"cuda\"\n");
        for expected in ["dictation.gpu", "off", "vulkan", "rocm", "cuda"] {
            assert!(problem.contains(expected), "{problem}");
        }
    }

    /// `[dictation] language` is `"auto"` or a lowercase two-letter Whisper code; everything else is refused
    /// at the key, naming both allowed shapes.
    #[test]
    fn the_dictation_language_is_auto_or_two_lowercase_letters() {
        for valid in ["auto", "en", "de"] {
            let config = parse(&format!("[dictation]\nlanguage = \"{valid}\"\n"))
                .expect("a valid language is accepted");
            assert_eq!(config.dictation.language, valid);
        }
        for invalid in ["", "EN", "eng", "e", "en-US", "12", " auto"] {
            let problem = problems_of(&format!("[dictation]\nlanguage = \"{invalid}\"\n"));
            assert!(problem.contains("dictation.language"), "{problem}");
            assert!(problem.contains("\"auto\""), "{problem}");
            assert!(problem.contains("lowercase two-letter"), "{problem}");
        }
    }

    #[test]
    fn a_partial_dictation_section_keeps_the_other_defaults() {
        let config =
            parse("[dictation]\nenabled = true\n").expect("one key of the section is a valid file");
        assert!(config.dictation.enabled);
        assert_eq!(config.dictation.language, "en");
        assert_eq!(config.dictation.gpu, DictationGpu::Off);
    }

    #[test]
    fn the_dictation_section_refuses_unknown_keys_and_wrong_kinds() {
        let unknown = problems_of("[dictation]\nmodel = \"x\"\n");
        assert!(
            unknown.contains("dictation.model: unknown key"),
            "{unknown}"
        );
        let wrong = problems_of("[dictation]\nenabled = \"yes\"\n");
        assert!(
            wrong.contains("dictation.enabled: expected boolean, found string"),
            "{wrong}"
        );
    }

    #[test]
    fn the_dictation_model_lives_under_the_data_root() {
        let config = Config {
            data_root: PathBuf::from("/srv/holosmith/data"),
            ..Config::default()
        };
        assert_eq!(
            config.dictation_model_path(),
            PathBuf::from("/srv/holosmith/data/dictation/model.bin")
        );
    }

    /// `[agent]`'s two deadlines are an hour and ten minutes unless the file says otherwise, and a negative one is
    /// refused at its own key like every other integer.
    ///
    /// The defaults are asserted by name rather than left to the golden file: a rendered subagent config that changed
    /// would change how long every session's delegated work may run. `EVERY_KEY` names values that are not the
    /// defaults, so `settings()` exercises the two setters as well.
    #[test]
    fn the_agent_deadlines_are_an_hour_and_ten_minutes_by_default() {
        let defaults = Config::default();
        assert_eq!(defaults.agent.subagent_timeout_ms, 3_600_000);
        assert_eq!(defaults.agent.subagent_checkpoint_ms, 600_000);
        let settings = settings();
        assert_eq!(settings.agent.subagent_timeout_ms, 1000);
        assert_eq!(settings.agent.subagent_checkpoint_ms, 500);
        // A file that names one of the two keeps the other's default: the section is `default` in serde's sense.
        let partial = parse("[agent]\nsubagent_timeout_ms = 120000\n")
            .expect("one key of a section is a valid file");
        assert_eq!(partial.agent.subagent_timeout_ms, 120_000);
        assert_eq!(partial.agent.subagent_checkpoint_ms, 600_000);
        for (text, key) in [
            (
                "[agent]\nsubagent_timeout_ms = -1\n",
                "agent.subagent_timeout_ms",
            ),
            (
                "[agent]\nsubagent_checkpoint_ms = -1\n",
                "agent.subagent_checkpoint_ms",
            ),
        ] {
            let problem = problems_of(text);
            assert!(problem.contains(key), "{text:?} answered {problem:?}");
            assert!(problem.contains("must not be negative"), "{problem}");
        }
    }

    #[test]
    fn the_agent_host_resource_dirs_are_clean_absolute_unique_paths() {
        assert!(Config::default().agent.skill_dirs.is_empty());
        assert!(Config::default().agent.prompt_dirs.is_empty());
        let config = parse(
            "[agent]\nskill_dirs = [\"/host/skills\", \"/host/more\"]\nprompt_dirs = [\"/host/prompts\"]\n",
        )
        .expect("a machine with host resource dirs is valid");
        assert_eq!(
            config.agent.skill_dirs,
            [PathBuf::from("/host/skills"), PathBuf::from("/host/more")]
        );
        assert_eq!(config.agent.prompt_dirs, [PathBuf::from("/host/prompts")]);

        for (text, key, expected) in [
            (
                "[agent]\nskill_dirs = [\"relative/skills\"]\n",
                "agent.skill_dirs",
                "must be an absolute path",
            ),
            (
                "[agent]\nprompt_dirs = [\"/host/../prompts\"]\n",
                "agent.prompt_dirs",
                "must not contain `.` or `..` components",
            ),
            (
                "[agent]\nskill_dirs = [\"/host/./skills\"]\n",
                "agent.skill_dirs",
                "must not contain `.` or `..` components",
            ),
            (
                "[agent]\nskill_dirs = [\"/host/skills\", \"/host/skills\"]\n",
                "agent.skill_dirs",
                "is listed twice",
            ),
            (
                "[agent]\nskill_dirs = [\"/host/shared\"]\nprompt_dirs = [\"/host/shared\"]\n",
                "agent.prompt_dirs",
                "is listed twice",
            ),
        ] {
            let problem = problems_of(text);
            assert!(problem.contains(key), "{text:?} answered {problem:?}");
            assert!(
                problem.contains(expected),
                "{text:?} answered {problem:?} instead of {expected:?}"
            );
        }
    }

    #[test]
    fn the_machine_catalogues_parse_into_typed_maps_and_keep_the_runc_default() {
        let config = parse(
            r#"
[runtimes]
sysbox = "sysbox-runc"

[devices]
esp32 = { path = "/dev/ttyUSB0", gid = 993, projects = ["demo", "other"] }
camera = { path = "/dev/video0" }

[devices.nested]
path = "/dev/ttyACM0"
gid = 20
"#,
        )
        .expect("a machine with catalogues is valid");
        assert_eq!(
            config
                .runtimes
                .get(&RuntimeName::parse("sysbox").expect("valid")),
            Some(&"sysbox-runc".to_string())
        );
        assert_eq!(
            config
                .runtimes
                .get(&RuntimeName::parse("runc").expect("default")),
            Some(&"runc".to_string()),
            "the built-in runc mapping is kept beside the file's rows"
        );
        let esp32 = config
            .devices
            .get(&DeviceName::parse("esp32").expect("valid"))
            .expect("esp32 parsed");
        assert_eq!(esp32.path, Path::new("/dev/ttyUSB0"));
        assert_eq!(esp32.gid, Some(993));
        assert_eq!(
            esp32.projects,
            Some(vec!["demo".to_string(), "other".to_string()])
        );
        let camera = config
            .devices
            .get(&DeviceName::parse("camera").expect("valid"))
            .expect("camera parsed");
        assert_eq!(camera.gid, None);
        assert_eq!(camera.projects, None);
        let nested = config
            .devices
            .get(&DeviceName::parse("nested").expect("valid"))
            .expect("nested parsed");
        assert_eq!(nested.path, Path::new("/dev/ttyACM0"));
        assert_eq!(nested.gid, Some(20));
    }

    #[test]
    fn catalogue_entries_refuse_unknown_fields_wrong_types_and_bad_values_at_their_key() {
        for (text, wanted) in [
            (
                "[runtimes]\nSysbox = \"sysbox-runc\"\n",
                "runtimes.Sysbox: runtime",
            ),
            (
                "[runtimes]\nsysbox = 5\n",
                "runtimes.sysbox: expected string, found integer",
            ),
            (
                "[runtimes]\nsysbox = \"/usr/bin/sysbox-runc\"\n",
                "runtimes.sysbox:",
            ),
            (
                "[devices]\nESP32 = { path = \"/dev/ttyUSB0\" }\n",
                "devices.ESP32: device",
            ),
            (
                "[devices]\nesp32 = \"ttyUSB0\"\n",
                "devices.esp32: expected a table",
            ),
            (
                "[devices]\nesp32 = { path = \"/dev/ttyUSB0\", mode = \"rw\" }\n",
                "devices.esp32.mode: unknown key",
            ),
            (
                "[devices]\nesp32 = { path = 3 }\n",
                "devices.esp32.path: expected string, found integer",
            ),
            (
                "[devices]\nesp32 = { path = \"dev/ttyUSB0\" }\n",
                "devices.esp32.path: must be an absolute path",
            ),
            (
                "[devices]\nesp32 = { gid = 993 }\n",
                "devices.esp32.path: is required",
            ),
            (
                "[devices]\nesp32 = { path = \"/dev/ttyUSB0\", gid = -1 }\n",
                "devices.esp32.gid: must be between 0",
            ),
            (
                "[devices]\nesp32 = { path = \"/dev/ttyUSB0\", projects = \"demo\" }\n",
                "devices.esp32.projects: expected array of strings",
            ),
            (
                "[devices]\nesp32 = { path = \"/dev/ttyUSB0\", projects = [\"../bad\"] }\n",
                "devices.esp32.projects:",
            ),
            (
                "[devices]\nesp32 = { path = \"/dev/ttyUSB0\", projects = [\"demo\", \"demo\"] }\n",
                "devices.esp32.projects:",
            ),
        ] {
            let problem = problems_of(text);
            assert!(
                problem.contains(wanted),
                "{text:?} answered {problem:?}, wanted {wanted:?}"
            );
        }
    }

    #[test]
    fn an_unknown_top_level_key_is_reported_with_its_position() {
        assert_eq!(
            problems_of("turn_timeout_mni = 45\n"),
            "config.toml:1:1: turn_timeout_mni: unknown key\n1 problem in config.toml\n"
        );
    }

    #[test]
    fn an_unknown_key_inside_a_section_keeps_its_full_path() {
        assert_eq!(
            problems_of("[merge]\ntargetz = [\"main\"]\n"),
            "config.toml:2:1: merge.targetz: unknown key\n1 problem in config.toml\n"
        );
        assert_eq!(
            problems_of("[egress]\nallowz = [\"x\"]\n"),
            "config.toml:2:1: egress.allowz: unknown key\n1 problem in config.toml\n"
        );
    }

    #[test]
    fn every_problem_in_a_broken_file_is_reported_at_once_in_file_order() {
        assert_eq!(
            problems_of(
                "turn_timeout_mni = 45\nmax_live_sessions = 0\n\n[egress]\nallowz = \"x\"\n"
            ),
            "config.toml:1:1: turn_timeout_mni: unknown key\n\
             config.toml:2:1: max_live_sessions: must be at least 1\n\
             config.toml:5:1: egress.allowz: unknown key\n\
             3 problems in config.toml\n"
        );
    }

    #[test]
    fn two_unknown_keys_are_both_reported() {
        assert_eq!(
            problems_of("turn_timeout_mni = 45\nstopped_ttl_dayz = 7\n"),
            "config.toml:1:1: turn_timeout_mni: unknown key\n\
             config.toml:2:1: stopped_ttl_dayz: unknown key\n\
             2 problems in config.toml\n"
        );
    }

    #[test]
    fn a_wrong_kind_names_what_was_expected_and_what_was_found() {
        assert_eq!(
            problems_of("max_live_sessions = \"three\"\n"),
            "config.toml:1:1: max_live_sessions: expected integer, found string\n\
             1 problem in config.toml\n"
        );
    }

    #[test]
    fn a_section_written_as_a_value_is_refused_once() {
        assert_eq!(
            problems_of("merge = 3\n"),
            "config.toml:1:1: merge: expected a table of settings, found integer\n\
             1 problem in config.toml\n"
        );
    }

    #[test]
    fn an_inline_table_is_read_like_a_table_header() {
        let config = parse("merge = { targets = [\"trunk\"] }\n")
            .expect("an inline table is the same TOML table");
        assert_eq!(config.merge.targets, ["trunk"]);
        // Its keys keep their positions, so problems inside one are still fixable.
        assert_eq!(
            problems_of("merge = { targetz = [\"main\"] }\n"),
            "config.toml:1:11: merge.targetz: unknown key\n1 problem in config.toml\n"
        );
        assert_eq!(
            problems_of("egress = { allow = [\"Crates.io\"] }\n"),
            "config.toml:1:12: egress.allow: \"Crates.io\" must be lowercase\n\
             1 problem in config.toml\n"
        );
    }

    #[test]
    fn a_syntax_error_is_the_one_problem_reported_and_it_has_a_span() {
        assert_eq!(
            problems_of("machine_name = \n"),
            "config.toml:1:16: string values must be quoted, expected literal string\n\
             1 problem in config.toml\n"
        );
    }

    #[test]
    fn a_duplicate_key_is_the_one_problem_reported_and_it_has_a_span() {
        assert_eq!(
            problems_of("machine_name = \"first\"\nmachine_name = \"second\"\n"),
            "config.toml:2:1: duplicate key\n1 problem in config.toml\n"
        );
    }

    #[test]
    fn backend_must_be_stub_or_docker() {
        // the config key: the two words are the ones `--backend` accepts, so a third spelling
        // is a problem here rather than a backend nobody can select.
        assert_eq!(
            problems_of("backend = \"Podman\"\n"),
            "config.toml:1:1: backend: must be stub or docker, not \"Podman\"\n\
             1 problem in config.toml\n"
        );
    }

    #[test]
    fn max_live_sessions_must_be_at_least_one() {
        assert_eq!(
            problems_of("max_live_sessions = 0\n"),
            "config.toml:1:1: max_live_sessions: must be at least 1\n1 problem in config.toml\n"
        );
    }

    #[test]
    fn stopped_ttl_days_must_be_at_least_one() {
        assert_eq!(
            problems_of("stopped_ttl_days = 0\n"),
            "config.toml:1:1: stopped_ttl_days: must be at least 1\n1 problem in config.toml\n"
        );
    }

    #[test]
    fn the_container_limits_must_be_positive() {
        // Docker reads `--cpus 0` and `--memory 0m` as *unlimited* and `--pids-limit 0` likewise, so a zero
        // is the opposite of what the key is for and each of the three refuses it (ADR-0036).
        assert_eq!(
            problems_of("container_cpus = 0\n"),
            "config.toml:1:1: container_cpus: must be at least 1 cpu, not 0\n1 problem in config.toml\n"
        );
        assert_eq!(
            problems_of("container_memory_mb = 0\n"),
            "config.toml:1:1: container_memory_mb: must be at least 1 MiB, not 0\n\
             1 problem in config.toml\n"
        );
        assert_eq!(
            problems_of("container_pids = 0\n"),
            "config.toml:1:1: container_pids: must be at least 1 process, not 0\n\
             1 problem in config.toml\n"
        );
    }

    #[test]
    fn an_empty_base_image_is_refused() {
        // An empty string is not a typo this can catch — it is one Docker refuses — but "no image at all"
        // is a value the validator can name, and naming it beats a container step whose sentence quotes
        // Docker's opinion about a name nobody meant to write.
        assert_eq!(
            problems_of("base_image = \"  \"\n"),
            "config.toml:1:1: base_image: must name an image, not an empty string\n\
             1 problem in config.toml\n"
        );
    }

    #[test]
    fn a_removed_key_is_refused_by_the_unknown_key_sentence() {
        // The package list and the retired deploy/hub/release keys are not keys any more. A machine's existing file
        // is refused rather than read with keys ignored, and the sentence is the walker's own `unknown key`.
        assert_eq!(
            problems_of("agent_toolchains = [\"node\"]\n"),
            "config.toml:1:1: agent_toolchains: unknown key\n1 problem in config.toml\n"
        );
        for (file, expected) in [
            (
                "role = \"both\"\n",
                "config.toml:1:1: role: unknown key\n1 problem in config.toml\n",
            ),
            (
                "hosts_seed = \"/etc/holosmith/hosts.toml\"\n",
                "config.toml:1:1: hosts_seed: unknown key\n1 problem in config.toml\n",
            ),
            (
                "allowed_hubs = [\"hub.example\"]\n",
                "config.toml:1:1: allowed_hubs: unknown key\n1 problem in config.toml\n",
            ),
            (
                "keep_releases = 4\n",
                "config.toml:1:1: keep_releases: unknown key\n1 problem in config.toml\n",
            ),
            (
                "[update]\nenabled = false\n",
                "config.toml:1:2: update: unknown key\n1 problem in config.toml\n",
            ),
            (
                "[update]\nsource = \"/tmp\"\n",
                "config.toml:1:2: update: unknown key\n1 problem in config.toml\n",
            ),
            (
                "container_prefix = \"smoke_\"\n",
                "config.toml:1:1: container_prefix: unknown key\n1 problem in config.toml\n",
            ),
            (
                "network_prefix = \"smoke_\"\n",
                "config.toml:1:1: network_prefix: unknown key\n1 problem in config.toml\n",
            ),
        ] {
            assert_eq!(problems_of(file), expected);
        }
    }

    #[test]
    fn the_previews_three_keys_are_refused_by_name() {
        // ADR-0151: the second listener is gone, so these three are keys this file used to document and no longer
        // does. A machine's existing file is refused rather than read with three keys ignored, and the sentence is
        // the walker's own `unknown key` — which is the one searching `docs/config.md`'s gone table finds the answer
        // to.
        for (file, key) in [
            ("preview_listen = \"127.0.0.1:8081\"\n", "preview_listen"),
            (
                "preview_origin = \"http://localhost:8081\"\n",
                "preview_origin",
            ),
            ("preview_upstream_port = 3000\n", "preview_upstream_port"),
        ] {
            assert_eq!(
                problems_of(file),
                format!("config.toml:1:1: {key}: unknown key\n1 problem in config.toml\n")
            );
        }
    }

    #[test]
    fn the_machine_build_cache_defaults_to_ten_gb_and_zero_switches_it_off() {
        assert_eq!(Config::default().machine_build_cache_gb, 10);
        assert_eq!(
            parse("machine_build_cache_gb = 0\n")
                .expect("zero is the off switch")
                .machine_build_cache_gb,
            0
        );
    }

    #[test]
    fn a_negative_machine_build_cache_is_refused() {
        assert_eq!(
            problems_of("machine_build_cache_gb = -1\n"),
            "config.toml:1:1: machine_build_cache_gb: must not be negative, not -1\n\
             1 problem in config.toml\n"
        );
    }

    #[test]
    fn a_negative_number_is_refused_with_its_value() {
        assert_eq!(
            problems_of("idle_stop_min = -1\n"),
            "config.toml:1:1: idle_stop_min: must not be negative, not -1\n1 problem in config.toml\n"
        );
    }

    #[test]
    fn a_number_too_large_for_the_field_is_refused_without_claiming_a_floor() {
        assert_eq!(
            problems_of("max_live_sessions = 5000000000\n"),
            "config.toml:1:1: max_live_sessions: must fit in 32 bits, not 5000000000\n\
             1 problem in config.toml\n"
        );
        assert_eq!(
            problems_of("max_live_sessions = -1\n"),
            "config.toml:1:1: max_live_sessions: must not be negative, not -1\n\
             1 problem in config.toml\n"
        );
    }

    #[test]
    fn a_two_key_rule_says_when_it_compares_a_built_in_default() {
        // S8: `data_root` is a kind error, so the typed value keeps the built-in default and
        // the roots rule compares `projects_root` against a path the file never named.
        assert_eq!(
            problems_of(&format!(
                "data_root = 5\nprojects_root = \"{}\"\n",
                default_data_root()
            )),
            "config.toml:1:1: data_root: expected string, found integer\n\
             config.toml:2:1: projects_root: must differ from data_root (data_root is the \
             built-in default): deleting data must never touch a repository\n\
             2 problems in config.toml\n"
        );
    }

    #[test]
    fn an_origin_must_be_a_scheme_and_an_authority() {
        assert_eq!(
            problems_of("control_origin = \"http://localhost:8080/ui\"\n"),
            "config.toml:1:1: control_origin: must not have a path, query or fragment, \
             not \"http://localhost:8080/ui\"\n1 problem in config.toml\n"
        );
        assert_eq!(
            problems_of("control_origin = \"ftp://localhost:8080\"\n"),
            "config.toml:1:1: control_origin: must start with http:// or https://, \
             not \"ftp://localhost:8080\"\n1 problem in config.toml\n"
        );
    }

    #[test]
    fn both_roots_must_be_absolute() {
        assert_eq!(
            problems_of("data_root = \"relative/data\"\n"),
            "config.toml:1:1: data_root: must be an absolute path\n1 problem in config.toml\n"
        );
        assert_eq!(
            problems_of("projects_root = \"relative/projects\"\n"),
            "config.toml:1:1: projects_root: must be an absolute path\n1 problem in config.toml\n"
        );
    }

    #[test]
    fn the_roots_must_not_be_equal_or_nested_in_either_direction() {
        assert_eq!(
            problems_of(&format!("projects_root = \"{}\"\n", default_data_root())),
            "config.toml:1:1: projects_root: must differ from data_root (data_root is the \
             built-in default): deleting data must never touch a repository\n\
             1 problem in config.toml\n"
        );
        assert_eq!(
            problems_of(&format!(
                "projects_root = \"{}/projects\"\n",
                default_data_root()
            )),
            "config.toml:1:1: projects_root: must not be inside data_root (data_root is the \
             built-in default): deleting data must never touch a repository\n\
             1 problem in config.toml\n"
        );
        assert_eq!(
            problems_of(&format!(
                "data_root = \"{}/data\"\n",
                default_projects_root()
            )),
            "config.toml:1:1: data_root: must not be inside projects_root (projects_root is the \
             built-in default): deleting data must never touch a repository\n\
             1 problem in config.toml\n"
        );
    }

    #[test]
    fn the_roots_are_compared_after_dropping_and_folding_dot_segments() {
        // A `..` that climbs out of the data root resolves inside it: the dangerous
        // direction, and the one a lexical comparison used to miss.
        assert_eq!(
            problems_of(
                "data_root = \"/var/lib/holosmith/data\"\n\
                 projects_root = \"/srv/../var/lib/holosmith/data/projects\"\n"
            ),
            "config.toml:2:1: projects_root: must not be inside data_root: deleting data must \
             never touch a repository\n1 problem in config.toml\n"
        );
        // A `..` that climbs out of the data root resolves outside it: not a collision.
        parse("projects_root = \"/var/lib/holosmith/../projects\"\n")
            .expect("a projects root outside the data root is valid, however it is spelled");
        // Folding also makes two spellings of one directory equal.
        assert_eq!(
            problems_of(&format!(
                "projects_root = \"{}/./data\"\n",
                default_root().display()
            )),
            "config.toml:1:1: projects_root: must differ from data_root (data_root is the \
             built-in default): deleting data must never touch a repository\n\
             1 problem in config.toml\n"
        );
    }

    #[test]
    fn a_docker_host_must_name_a_transport() {
        for transport in [
            "unix:///run/user/1000/docker.sock",
            "tcp://127.0.0.1:2375",
            "ssh://me@box",
        ] {
            parse(&format!("docker_host = \"{transport}\"\n"))
                .expect("unix, tcp and ssh are the transports docker -H takes");
        }
        assert_eq!(
            problems_of("docker_host = \"npipe://x\"\n"),
            "config.toml:1:1: docker_host: must start with unix://, tcp:// or ssh://, not \
             \"npipe://x\"\n1 problem in config.toml\n"
        );
    }

    #[test]
    fn an_owner_must_be_one_word_and_not_empty() {
        assert_eq!(
            problems_of("owner = \"  \"\n"),
            "config.toml:1:1: owner: must not be empty\n1 problem in config.toml\n"
        );
        assert_eq!(
            problems_of("owner = \"me now\"\n"),
            "config.toml:1:1: owner: must not contain whitespace: it is a Tailscale login name\n\
             1 problem in config.toml\n"
        );
    }

    #[test]
    fn the_host_allow_lists_take_bare_names() {
        assert_eq!(
            problems_of("allowed_hosts = [\"http://x:80\"]\n"),
            "config.toml:1:1: allowed_hosts: \"http://x:80\" must be a bare host name or [IPv6] \
             literal: letters, digits, dot, dash and underscore only, no scheme, path or port\n\
             1 problem in config.toml\n"
        );
    }

    #[test]
    fn a_bracketed_ipv6_literal_can_be_allow_listed() {
        // A browser sends `Host: [::1]:8080`, so has to be able to match `[::1]`.
        let config = parse(
            "control_listen = \"[::1]:8080\"\nallowed_hosts = [\"[::1]\", \"[2001:db8::1]\"]\n",
        )
        .expect("an IPv6 binding must be allow-listable");
        assert_eq!(config.allowed_hosts, ["[::1]", "[2001:db8::1]"]);
        for name in ["[::1]:8080", "[not-an-address]", "::1"] {
            assert_eq!(
                problems_of(&format!("allowed_hosts = [\"{name}\"]\n")),
                format!(
                    "config.toml:1:1: allowed_hosts: \"{name}\" must be a bare host name or \
                     [IPv6] literal: letters, digits, dot, dash and underscore only, no scheme, \
                     path or port\n1 problem in config.toml\n"
                )
            );
        }
    }

    #[test]
    fn merge_targets_must_be_plain_branch_names() {
        let message = "must be a plain branch name: no whitespace or control characters, no \"..\", \
                       no \"@{\", not \"@\", no leading \"-\", none of ~^:?*[\\, no trailing \
                       \"/\" or \".\", no empty component, none beginning with \".\" and none \
                       ending in \".lock\"";
        for name in [
            "a..b",
            "-bad",
            "a/",
            "@",
            "a.",
            "@{upstream}",
            "a//b",
            "a/.b",
            "a.lock",
            "a/b.lock",
        ] {
            assert_eq!(
                problems_of(&format!("[merge]\ntargets = [\"{name}\"]\n")),
                format!(
                    "config.toml:2:1: merge.targets: {name:?} {message}\n1 problem in config.toml\n"
                )
            );
        }
        // A C0 control character arrives escaped in the file and is named escaped again.
        assert_eq!(
            problems_of("[merge]\ntargets = [\"a\\u0001b\"]\n"),
            format!(
                "config.toml:2:1: merge.targets: \"a\\u{{1}}b\" {message}\n\
                 1 problem in config.toml\n"
            )
        );
    }

    #[test]
    fn publish_remotes_must_be_plain_remote_names() {
        assert_eq!(
            problems_of("[publish]\nremotes = [\"-origin\"]\n"),
            "config.toml:2:1: publish.remotes: \"-origin\" must be a remote name: letters, digits, \
             dot, underscore and dash, not starting with \"-\"\n1 problem in config.toml\n"
        );
    }

    #[test]
    fn egress_domains_must_be_lowercase_bare_names() {
        assert_eq!(
            problems_of("[egress]\nallow = [\"Crates.io\"]\n"),
            "config.toml:2:1: egress.allow: \"Crates.io\" must be lowercase\n1 problem in config.toml\n"
        );
        for name in ["*.io", "https://crates.io", "crates.io:443"] {
            assert_eq!(
                problems_of(&format!("[egress]\nallow = [\"{name}\"]\n")),
                format!(
                    "config.toml:2:1: egress.allow: \"{name}\" must be a bare domain with no scheme, \
                     path, port or wildcard\n1 problem in config.toml\n"
                )
            );
        }
    }

    #[test]
    fn a_list_may_not_hold_the_same_value_twice() {
        assert_eq!(
            problems_of("[merge]\ntargets = [\"main\", \"main\"]\n"),
            "config.toml:2:1: merge.targets: \"main\" is listed twice\n1 problem in config.toml\n"
        );
        assert_eq!(
            problems_of("[egress]\nallow = [\"a.io\", \"a.io\"]\n"),
            "config.toml:2:1: egress.allow: \"a.io\" is listed twice\n1 problem in config.toml\n"
        );
    }

    #[test]
    fn an_empty_list_is_allowed_because_it_disables_the_thing() {
        let config =
            parse("[merge]\ntargets = []\n[publish]\nremotes = []\n[egress]\nallow = []\n")
                .expect("empty lists are valid");
        assert!(config.merge.targets.is_empty());
        assert!(config.publish.remotes.is_empty());
        assert!(config.egress.allow.is_empty());
    }

    #[test]
    fn the_optional_keys_are_absent_unless_the_file_sets_them() {
        let config = Config::default();
        assert_eq!(config.owner, None);
        assert_eq!(config.docker_host, None);
    }

    #[test]
    fn secrets_live_below_the_data_root() {
        assert_eq!(
            settings().secrets_path(),
            Path::new("/var/lib/holosmith/data/secrets/keys.toml")
        );
        assert_eq!(
            Config::default().secrets_path(),
            Path::new("/var/lib/holosmith/data/secrets/keys.toml")
        );
    }

    #[test]
    fn describe_names_the_file_or_the_path_that_held_none() {
        let loaded = LoadedConfig::defaults(Path::new("/etc/holosmith/config.toml"));
        assert_eq!(
            loaded.describe(),
            "none at /etc/holosmith/config.toml, using defaults"
        );
        let from_file = LoadedConfig {
            config: Config::default(),
            source: ConfigSource::File,
            path: PathBuf::from("/etc/holosmith/config.toml"),
        };
        assert_eq!(from_file.describe(), "/etc/holosmith/config.toml");
    }

    #[test]
    fn the_two_roots_default_under_the_fixed_root() {
        let defaults = Config::default();
        assert_eq!(defaults.data_root, Path::new("/var/lib/holosmith/data"));
        assert_eq!(
            defaults.projects_root,
            Path::new("/var/lib/holosmith/projects")
        );
        assert_eq!(defaults.data_root, default_root().join(DATA_DIR));
        assert_eq!(defaults.projects_root, default_root().join(PROJECTS_DIR));
        assert!(
            defaults.data_root.is_absolute() && defaults.projects_root.is_absolute(),
            "a default root has to be an absolute path: {:?} {:?}",
            defaults.data_root,
            defaults.projects_root
        );
    }

    #[test]
    fn the_default_path_is_the_fixed_config_file() {
        let resolved = ConfigPath::resolve(None);
        assert_eq!(resolved.path, config_path());
        assert_eq!(resolved.origin, PathOrigin::Default);
        assert_eq!(config_path(), Path::new("/var/lib/holosmith/config.toml"));
    }

    #[test]
    fn load_finds_the_default_path_and_does_not_need_a_file_there() {
        let resolved = ConfigPath::resolve(None);
        let default = resolved.path.clone();
        // A machine with a real config is the deployed case, not a failure — and so is one whose root is not
        // readable by this user, where `exists()` answers false because the `stat` itself is refused.
        match std::fs::read_to_string(&default) {
            Ok(_) => {
                eprintln!("SKIP: {} exists on this machine", default.display());
                return;
            }
            Err(error) if error.kind() == ErrorKind::PermissionDenied => {
                eprintln!("SKIP: {} cannot be read on this machine", default.display());
                return;
            }
            Err(_) => {}
        }
        let loaded = Config::load(None).expect("a missing default file is not an error");
        assert_eq!(loaded.path, default);
        assert_eq!(loaded.source, ConfigSource::Defaults);
        assert_eq!(loaded.config, Config::default());
    }

    #[test]
    fn load_refuses_a_missing_file_the_operator_named() {
        let path = PathBuf::from("/nonexistent/holosmith/config.toml");
        match Config::load(Some(path.clone())) {
            Err(LoadError::Missing(missing)) => assert_eq!(missing, path),
            other => panic!("expected a missing-file error, got {other:?}"),
        }
    }

    #[test]
    fn the_serde_belt_rejects_what_the_walk_rejects() {
        // The belt never runs on a document the walk called clean, so this is the only way
        // to prove it is wired at all: `deny_unknown_fields` must actually refuse.
        for text in ["turn_timeout_mni = 45\n", "[merge]\ntargetz = [\"main\"]\n"] {
            let document = toml_edit::Document::parse(text).expect("the document parses");
            let refused = Config::deserialize(toml_edit::de::Deserializer::from(document));
            assert!(
                refused.is_err(),
                "the belt accepted {text:?}, so deny_unknown_fields is not doing its job"
            );
        }
    }

    fn overridden(port: Option<u16>, data_root: Option<&str>) -> Config {
        let mut config = settings();
        config.apply_overrides(&Overrides {
            port,
            data_root: data_root.map(PathBuf::from),
        });
        config
    }

    #[test]
    fn the_port_override_moves_the_listener_and_the_origin() {
        let config = overridden(Some(9123), None);
        assert_eq!(config.control_listen, socket("127.0.0.1:9123"));
        assert_eq!(
            config.control_origin.as_str(),
            "https://control.example:9123",
            "a browser sends the origin it read; the scheme and host stay"
        );
    }

    #[test]
    fn an_origin_moves_to_another_port_and_keeps_scheme_and_host() {
        let cases = [
            // A browser never sends a default port, so the rewrite does not write one either.
            ("http://localhost:8080", 80, "http://localhost"),
            ("https://hub.example", 443, "https://hub.example"),
            ("https://hub.example", 8443, "https://hub.example:8443"),
            ("http://[::1]:8080", 9999, "http://[::1]:9999"),
            ("https://[2001:db8::1]", 443, "https://[2001:db8::1]"),
        ];
        for (text, port, expected) in cases {
            let origin = Origin::parse(text).expect("a valid origin");
            assert_eq!(origin.with_port(port).as_str(), expected);
        }
    }

    #[test]
    fn an_origin_answers_its_own_host_and_port_or_neither() {
        // The three readers needed — and the one rule they share: a bracketed IPv6 literal may itself contain
        // colons, so only the brackets delimit its host, and a literal that is not closed is not an origin rather
        // than a host somebody guessed at.
        let cases = [
            ("http://localhost:8080", Some("localhost"), Some(8080)),
            ("http://localhost", Some("localhost"), Some(80)),
            (
                "https://box.tail1234.ts.net",
                Some("box.tail1234.ts.net"),
                Some(443),
            ),
            ("http://[::1]:8080", Some("[::1]"), Some(8080)),
            ("https://[2001:db8::1]", Some("[2001:db8::1]"), Some(443)),
            // A port that is not a number is not a port: `port` answers `None` and the host is still readable, which
            // is what lets the registry refuse it as a *port* rather than as an origin.
            (
                "https://box.tail1234.ts.net:abc",
                Some("box.tail1234.ts.net"),
                None,
            ),
            (
                "https://box.tail1234.ts.net:99999",
                Some("box.tail1234.ts.net"),
                None,
            ),
            (
                "https://box.tail1234.ts.net:",
                Some("box.tail1234.ts.net"),
                None,
            ),
            // Not an origin at all.
            ("http://[::1", None, None),
            ("no-scheme:8080", None, None),
        ];
        for (text, host, port) in cases {
            let origin = Origin(text.to_string());
            assert_eq!(origin.host(), host, "{text}");
            assert_eq!(origin.port(), port, "{text}");
        }
        // An unterminated literal is returned unchanged rather than fabricated into a host: the drift this one
        // function replaced.
        assert_eq!(
            Origin("http://[::1".to_string()).with_port(8080).as_str(),
            "http://[::1"
        );
    }

    #[test]
    fn a_loopback_origin_has_the_other_loopback_spellings_of_itself() {
        // Same scheme and port, another of the three names the machine answers on: what a page
        // opened by IP sends to a config that says `localhost`.
        let cases = [
            (
                "http://localhost:8080",
                vec!["http://127.0.0.1:8080", "http://[::1]:8080"],
            ),
            (
                "http://127.0.0.1:8080",
                vec!["http://localhost:8080", "http://[::1]:8080"],
            ),
            (
                "https://[::1]:8443",
                vec!["https://localhost:8443", "https://127.0.0.1:8443"],
            ),
            // A scheme's own port is never written, exactly as `with_port` never writes it — whether the config
            // left it out or spelled it.
            ("http://localhost", vec!["http://127.0.0.1", "http://[::1]"]),
            (
                "http://localhost:80",
                vec!["http://127.0.0.1", "http://[::1]"],
            ),
        ];
        for (text, expected) in cases {
            let origin = Origin::parse(text).expect("a valid origin");
            let aliases: Vec<String> = origin
                .loopback_aliases()
                .iter()
                .map(|alias| alias.as_str().to_string())
                .collect();
            assert_eq!(aliases, expected, "{text}");
        }
    }

    #[test]
    fn only_a_loopback_origin_has_aliases() {
        // A named origin is one name: a second spelling would be an origin nobody configured, and
        // the tailnet name a deployed machine serves is exactly the case that must not widen.
        for text in [
            "https://control.example:8443",
            "https://box.tail1234.ts.net",
            "http://localhost.example:8080",
            "http://[2001:db8::1]:8080",
        ] {
            let origin = Origin::parse(text).expect("a valid origin");
            assert!(origin.loopback_aliases().is_empty(), "{text}");
        }
        // An origin with no readable host has nothing to swap, so it has no alias either.
        assert!(
            Origin("http://[::1".to_string())
                .loopback_aliases()
                .is_empty()
        );
    }

    #[test]
    fn the_data_dir_override_replaces_the_data_root() {
        let config = overridden(None, Some("/tmp/holosmith-data"));
        assert_eq!(config.data_root, Path::new("/tmp/holosmith-data"));
        assert_eq!(
            config.projects_root,
            Path::new("/var/lib/holosmith/projects")
        );
    }

    #[test]
    fn a_data_dir_that_is_not_utf8_is_still_a_path() {
        let mut config = Config::default();
        let odd = PathBuf::from(std::ffi::OsString::from_vec(vec![b'/', 0xff, b'x']));
        config.apply_overrides(&Overrides {
            port: None,
            data_root: Some(odd.clone()),
        });
        assert_eq!(config.data_root, odd);
    }

    #[test]
    fn a_valid_override_reports_nothing() {
        assert!(
            overridden(Some(9123), Some("/tmp/holosmith-data"))
                .override_problems()
                .is_empty()
        );
    }

    #[test]
    fn a_relative_data_dir_is_refused_in_the_config_passes_words() {
        // The config pass refuses a relative `data_root` in the file, and `--data-dir` answers
        // to the same rule: that the controller creates no directory does not make the root valid
        // (ADR-0006 — one typed value, validated once, whichever layer set it).
        assert_eq!(
            overridden(None, Some("relative/data")).override_problems(),
            vec!["data_root: must be an absolute path"]
        );
    }

    #[test]
    fn a_data_dir_that_overlaps_projects_root_is_refused() {
        // `/var/lib/holosmith/projects` is the fixture's projects_root: the same path the file may
        // not name, refused from the CLI with the file's own sentence.
        assert_eq!(
            overridden(None, Some("/var/lib/holosmith/projects")).override_problems(),
            vec![
                "projects_root: must differ from data_root: deleting data must never touch a \
                 repository"
            ]
        );
        assert_eq!(
            overridden(None, Some("/var/lib/holosmith/projects/data")).override_problems(),
            vec![
                "data_root: must not be inside projects_root: deleting data must never touch a \
                 repository"
            ]
        );
    }

    #[test]
    fn only_the_core_config_module_names_toml_edit() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("the workspace root above the crate directory exists");
        let source = root.join("crates");
        let config = root.join("crates/holosmith-core/src/config");
        let mut offenders = Vec::new();
        let mut scanned = 0;
        let mut pending = vec![source.clone()];
        while let Some(directory) = pending.pop() {
            let Ok(entries) = fs::read_dir(&directory) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    pending.push(path);
                    continue;
                }
                if path.extension().is_none_or(|extension| extension != "rs") {
                    continue;
                }
                scanned += 1;
                let Ok(text) = fs::read_to_string(&path) else {
                    continue;
                };
                if text.contains("toml_edit") && !path.starts_with(&config) {
                    offenders.push(path.display().to_string());
                }
            }
        }
        // Without this a moved source tree would leave the walk empty and the guard green.
        assert!(scanned > 0, "no .rs files under {}", source.display());
        assert!(
            offenders.is_empty(),
            "only holosmith-core's config/ may parse TOML, but these files name toml_edit: {offenders:?}"
        );
    }
}
