//! The shared mount contract: where a session's worktree, git tree, agent home and helper binary live.

use std::fmt;
use std::path::{Path, PathBuf};

pub const WORKDIR: &str = "/work";

/// The directory under the data root every session's own files live in.
pub const SESSIONS: &str = "sessions";

/// The subdirectory of a session directory that holds the inner Docker daemon's data.
pub const DOCKER_STORAGE: &str = "docker";

/// The variable naming the container build cache root to a session's product build path.
pub const BUILD_CACHE_ENV: &str = "HOLOSMITH_BUILD_CACHE";

/// Where a Sysbox session finds the mounted machine build cache.
pub const BUILD_CACHE_CONTAINER_ROOT: &str = "/var/cache/holosmith/buildkit";

/// Where a Sysbox session finds the generic base image's mounted cache scope.
pub const BUILD_CACHE_BASE_CONTAINER_DIR: &str = "/var/cache/holosmith/buildkit/base";

/// Where a Sysbox session finds its own project's mounted cache scope.
pub const BUILD_CACHE_PROJECT_CONTAINER_DIR: &str = "/var/cache/holosmith/buildkit/project";

/// `<data_root>/cache/buildkit`: the host-owned BuildKit layer cache root.
pub fn build_cache_root(data_root: &Path) -> PathBuf {
    data_root.join("cache").join("buildkit")
}

/// `<data_root>/cache/buildkit/base`: the generic base image's cache scope.
pub fn build_cache_base_dir(data_root: &Path) -> PathBuf {
    build_cache_root(data_root).join("base")
}

/// `<data_root>/cache/buildkit/projects`: the parent of every project's cache scope.
pub fn build_cache_projects_dir(data_root: &Path) -> PathBuf {
    build_cache_root(data_root).join("projects")
}

/// `<data_root>/cache/buildkit/projects/<project>`: one project's recipe cache scope.
///
/// `project` is one validated path segment wherever a caller derives this path.
pub fn build_cache_project_dir(data_root: &Path, project: &str) -> PathBuf {
    build_cache_projects_dir(data_root).join(project)
}

/// `<data_root>/bin/holosmith`: the session helper at the one path a controller and the host Docker daemon can both
/// name.
///
/// A session's container runs the helper mounted read-only, and the daemon resolves a bind source in the host's
/// namespace. The path therefore lives under the shared data root rather than beside either role's binary: the broker
/// stages its embedded helper there on boot, and the controller names the same path in every session request.
pub fn session_helper_path(data_root: &Path) -> PathBuf {
    data_root.join("bin").join("holosmith")
}

/// `<data_root>/sessions/<id>`: where a session's private files live.
///
/// `session_id` is a row's id and must already be one safe path segment; the callers that derive a path from a
/// request validate it before asking.
pub fn session_dir(data_root: &Path, session_id: &str) -> PathBuf {
    data_root.join(SESSIONS).join(session_id)
}

/// `<data_root>/sessions/<id>/docker`: the inner Docker daemon's data root for a Sysbox session.
pub fn session_docker_dir(data_root: &Path, session_id: &str) -> PathBuf {
    session_dir(data_root, session_id).join(DOCKER_STORAGE)
}

/// One host owner, as the `uid:gid` pair a trusted ownership helper chowns a worktree to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorktreeOwner {
    pub uid: u32,
    pub gid: u32,
}

impl WorktreeOwner {
    pub fn new(uid: u32, gid: u32) -> Self {
        Self { uid, gid }
    }

    /// The `uid:gid` spelling `chown` takes.
    pub fn spec(self) -> String {
        format!("{}:{}", self.uid, self.gid)
    }

    /// Whether `path`'s own inode (not a symlink's target) carries this owner.
    pub fn owns(self, path: &Path) -> std::io::Result<bool> {
        use std::os::unix::fs::MetadataExt as _;
        let metadata = std::fs::symlink_metadata(path)?;
        Ok(metadata.uid() == self.uid && metadata.gid() == self.gid)
    }
}

/// Why a worktree could not be walked to find entries owned by someone else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnershipScanError {
    pub path: PathBuf,
    pub detail: String,
}

impl fmt::Display for OwnershipScanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} could not be read while checking worktree ownership: {}",
            self.path.display(),
            self.detail
        )
    }
}

impl std::error::Error for OwnershipScanError {}

/// Every entry under `root` (including `root` itself) whose inode is not owned by `owner`.
///
/// The walk is physical: a symlink is checked as the link itself and never followed, so a session that replaced
/// a directory with a link outside its worktree cannot make the broker report or adopt a foreign tree. Entries
/// are sorted for a deterministic answer. A missing root is the error arm; the caller decides whether an absent
/// worktree is a no-op. A directory the scanner cannot read is also an error, because a tree it could not finish
/// walking has not been shown to be already owned.
pub fn ownership_mismatches(
    root: &Path,
    owner: WorktreeOwner,
) -> Result<Vec<PathBuf>, OwnershipScanError> {
    let mut found = Vec::new();
    walk(root, owner, &mut found)?;
    found.sort();
    Ok(found)
}

fn walk(
    path: &Path,
    owner: WorktreeOwner,
    found: &mut Vec<PathBuf>,
) -> Result<(), OwnershipScanError> {
    use std::os::unix::fs::MetadataExt as _;
    let metadata = std::fs::symlink_metadata(path).map_err(|error| OwnershipScanError {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    if metadata.uid() != owner.uid || metadata.gid() != owner.gid {
        found.push(path.to_path_buf());
    }
    if !metadata.file_type().is_dir() {
        return Ok(());
    }
    let entries = std::fs::read_dir(path).map_err(|error| OwnershipScanError {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    for entry in entries {
        let entry = entry.map_err(|error| OwnershipScanError {
            path: path.to_path_buf(),
            detail: error.to_string(),
        })?;
        walk(&entry.path(), owner, found)?;
    }
    Ok(())
}

/// The variable that tells anything inside the container which session it is (spec item 1).
pub const SESSION_ID_ENV: &str = "HS_SESSION_ID";

/// The terminal's type, and the value a session's container is told it has.
///
/// A program that draws a full-screen interface asks the terminfo database what its terminal can do, and a container
/// started without a local terminal is given `TERM` **empty** — measured, and the reason a terminal-allocating helper
/// alone is not enough for pi's screen. The value is the image's own: `infocmp xterm-256color` answers inside it.
pub const TERM_ENV: &str = "TERM";

/// The value [`TERM_ENV`] carries: the terminal the pty is, described by the entries the image carries.
pub const TERM_VALUE: &str = "xterm-256color";

/// The prefix of every container name: `s_<id>` (spec item 6).
pub const NAME_PREFIX: &str = "s_";

/// The prefix of every session network: `agents_<id>` (spec item 2).
pub const NETWORK_PREFIX: &str = "agents_";

/// The prefix of every companion container's own name segment: `c_<session_id>_<companion>`.
pub const COMPANION_PREFIX: &str = "c_";

/// The egress proxy's fixed container name (spec item 2).
///
/// One per machine, not one per session: an egress-proxy Compose service is attached to the machine's `egress`
/// network and, per session, to that session's own network ([`PROXY_ALIAS`] is how a container finds it).
pub const PROXY_NAME: &str = "egress-proxy";

/// The name a session's container resolves the egress proxy by (spec item 2's `http://egress-proxy:3128`).
///
/// A **network alias** equal to the fixed container name: the proxy is joined to a session's network with
/// `docker network connect --alias`, and Docker's embedded DNS answers a container's name and its aliases on
/// the networks the asker shares with it. Nothing resolves outside the session's own networks, which is the
/// other half of "resolve nothing externally".
pub const PROXY_ALIAS: &str = "egress-proxy";

/// The variable a session's container finds the proxy in, and the only route out it has (spec item 2).
pub const PROXY_ENV: &str = "HTTPS_PROXY";

/// The port every egress proxy listens on inside the session's network.
pub const PROXY_PORT: u16 = 3128;

/// The narrow pinned-source proxy's fixed container name.
pub const PINNED_PROXY_NAME: &str = "pinned-proxy";

/// The network alias a session's inner Docker daemon resolves the pinned-source proxy by (equal to the fixed name).
pub const PINNED_PROXY_ALIAS: &str = "pinned-proxy";

/// The port the pinned-source proxy listens on inside a session network.
pub const PINNED_PROXY_PORT: u16 = 3129;

/// The variable a session carries naming the pinned-source proxy, for `session-init` to configure the inner daemon.
pub const PINNED_PROXY_ENV: &str = "HOLOSMITH_SESSION_PINNED_PROXY";

/// The pinned-source proxy's URL inside a session network, without any credential.
pub fn pinned_proxy_url() -> String {
    format!("http://{PINNED_PROXY_ALIAS}:{PINNED_PROXY_PORT}")
}

/// The hosts a session's inner daemon and package managers reach directly instead of through the pinned proxy:
/// loopback and the machine's other fixed proxy aliases.
pub const PINNED_NO_PROXY: &str = "localhost,127.0.0.1,::1,key-proxy,mcp-proxy,egress-proxy";

/// The Docker CLI config a session uses for its inner builds, for the pinned proxy at `url`.
///
/// The file lives at `<DOCKER_CONFIG>/config.json`, which `session-init` writes before the inner daemon starts.
pub fn docker_proxy_config_for(url: &str) -> String {
    serde_json::json!({
        "proxies": {
            "default": {
                "httpProxy": url,
                "httpsProxy": url,
                "noProxy": PINNED_NO_PROXY,
            }
        }
    })
    .to_string()
}

/// The Docker CLI config for the machine's pinned proxy URL.
pub fn docker_proxy_config() -> String {
    docker_proxy_config_for(&pinned_proxy_url())
}

/// The proxy environment variables a session's inner daemon carries and the Docker CLI shim overrides on the real
/// CLI's child environment.
///
/// One list for both owners: `session-init` sets these on `dockerd`, and the shim sets them to the session's
/// resolved pinned proxy before exec'ing the Docker CLI so BuildKit's registry metadata fetch uses the pinned proxy
/// instead of the agent's egress proxy.
pub const DOCKER_PROXY_ENV_KEYS: [&str; 6] = [
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "http_proxy",
    "https_proxy",
    "NO_PROXY",
    "no_proxy",
];

/// The environment a session's inner `dockerd` carries, for the pinned proxy at `url`.
pub fn dockerd_proxy_environment_for(url: &str) -> Vec<(&'static str, String)> {
    DOCKER_PROXY_ENV_KEYS
        .into_iter()
        .map(|key| {
            let value = match key {
                "NO_PROXY" | "no_proxy" => PINNED_NO_PROXY,
                _ => url,
            };
            (key, value.to_string())
        })
        .collect()
}

/// The environment a session's inner `dockerd` carries so its pulls and builds use the pinned-source proxy.
pub fn dockerd_proxy_environment() -> Vec<(&'static str, String)> {
    dockerd_proxy_environment_for(&pinned_proxy_url())
}

/// The apt configuration that sends both HTTP and HTTPS acquisitions through the pinned proxy at `url`.
pub fn apt_proxy_config_for(url: &str) -> String {
    format!("Acquire::http::Proxy \"{url}\";\nAcquire::https::Proxy \"{url}\";\n")
}

/// The npm configuration that sends requests through the pinned proxy at `url`, keeping the pinned registry.
pub fn npm_config_for(url: &str) -> String {
    format!(
        "proxy={url}\nhttps-proxy={url}\nregistry=https://registry.npmjs.org/\nstrict-ssl=true\n"
    )
}

/// The value [`PROXY_ENV`] carries for a session: `http://<id>@egress-proxy:3128`.
///
/// The session id is the proxy's **username**, which is how a request is attributed to a session (item 2), and
/// the password is empty — nothing checks it, and a secret in an environment variable is exactly what item 2
/// forbids. `NO_PROXY=key-proxy,mcp-proxy` (`agent::ENVIRONMENT`) keeps both proxy aliases off this route:
/// the key proxy is what makes a model work, not this one, and a session's MCP url is plaintext on its own network,
/// which no proxy variable should be offered the chance to rewrite (ADR-0100).
pub fn proxy_url(session_id: &str) -> String {
    format!("http://{session_id}@{PROXY_ALIAS}:{PROXY_PORT}")
}

/// The file inside a session's pi-home that gives its commits an author.
///
/// Not pi's: git's global config, in the one writable directory a session has. A container's `$HOME` is the
/// image's, and the image carries no `/etc/gitconfig`, so without this file `git var GIT_AUTHOR_IDENT` answers
/// `Author identity unknown` and every `git commit` an agent makes fails until it passes
/// `-c user.name=… -c user.email=…` itself (ADR-0103).
pub const GIT_CONFIG_FILE: &str = "gitconfig";

/// The variable that names [`GIT_CONFIG_FILE`] to every git process in the container.
///
/// Named for the idea, like [`PROXY_ENV`] and [`SESSION_ID_ENV`], because the value is a path the container's
/// pi-home composes and no other module spells.
pub const GIT_CONFIG_ENV: &str = "GIT_CONFIG_GLOBAL";

/// The author pair this build gives every commit: a session's own, a merge's, and the identity a container's
/// terminal commits with.
///
/// One constant because one build stamps one author: [`git_config`] writes it for every git process in a session's
/// container ([`GIT_CONFIG_FILE`]), and `merge` passes it as `-c user.name=… -c user.email=…` on the commit
/// it makes, so a session's history and the merge that lands it name the same author (ADR-0103). It is not a
/// credential: `user.name` and `user.email` are two strings every `git log` prints.
pub const IDENTITY: [(&str, &str); 2] = [
    ("user.name", "holosmith"),
    ("user.email", "holosmith@localhost"),
];

/// What [`GIT_CONFIG_FILE`] holds: one `[user]` section, from [`IDENTITY`].
///
/// The pair a **Merge** commit already carries, so a session's history and the commit that lands it name one
/// author. It is not a credential: `user.name` and `user.email` are two strings every `git log`
/// prints, and this file holds those two and nothing else (ADR-0103).
pub fn git_config() -> String {
    let mut text = String::from("[user]\n");
    for (key, value) in IDENTITY {
        let name = key.strip_prefix("user.").unwrap_or(key);
        text.push_str(&format!("\t{name} = {value}\n"));
    }
    text
}

/// A session's private network: `agents_<id>`.
///
/// Passed in rather than read from a global so that the name a container joins and the name the reconcile sweeps
/// are composed by the same function — the sweep compares with `strip_prefix` (`reconcile`), so a name built any
/// other way is a session the next boot takes away.
pub fn network_name(session_id: &str) -> String {
    format!("{NETWORK_PREFIX}{session_id}")
}

/// A session's container: `s_<id>`.
///
/// The twin of [`network_name`] and named for the same reason: [`NAME_PREFIX`] alone is the build's half of the
/// name, and a caller that spells the other half itself is a caller that can drift from the reconcile's reader.
pub fn container_name(session_id: &str) -> String {
    format!("{NAME_PREFIX}{session_id}")
}

/// Every companion of one session carries this prefix: `c_<session_id>_`.
pub fn companion_session_prefix(session_id: &str) -> String {
    format!("{COMPANION_PREFIX}{session_id}_")
}

/// One companion's container name: `c_<session_id>_<companion>`.
pub fn companion_name(session_id: &str, companion: &str) -> String {
    format!("{}{companion}", companion_session_prefix(session_id))
}

/// What a mount's source must be on disk.
///
/// It matters because the two are not interchangeable in Docker's eyes: `-v` of a directory and `-v` of a
/// file are different mount kinds, and a missing source is created as a directory either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Directory,
    File,
}

impl Source {
    fn describe(self) -> &'static str {
        match self {
            Self::Directory => "directory",
            Self::File => "file",
        }
    }

    /// Whether `path` is this kind of thing *on the host*.
    fn holds(self, path: &Path) -> bool {
        match self {
            Self::Directory => path.is_dir(),
            // `is_file` follows a symlink: a linked `.git/config` is still a file git reads.
            Self::File => path.is_file(),
        }
    }
}

/// One bind mount: where the host has it, where the container finds it, and whether it is writable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub host: PathBuf,
    pub at: PathBuf,
    pub read_only: bool,
    pub source: Source,
}

impl Mount {
    /// The `-v host:at[:ro]` argument Docker takes.
    ///
    /// One string rather than `--mount type=bind,src=…`, because the spec writes `-v` and because the
    /// short form is what the measurement in ADR-0035 was taken with.
    pub fn argument(&self) -> String {
        let host = self.host.display();
        let at = self.at.display();
        if self.read_only {
            format!("{host}:{at}:ro")
        } else {
            format!("{host}:{at}")
        }
    }
}

/// The two host paths a session's mounts need from its worktree: the files directory and its repository.
///
/// One value rather than two interchangeable `&Path` parameters, because swapping them compiles and mounts the wrong
/// tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorktreePaths<'a> {
    /// `<projects_root>/.worktrees/<id>`: the agent's files, mounted at `/work`.
    pub path: &'a Path,
    /// `<projects_root>/<project>`: the repository whose `.git` is mounted.
    pub repository: &'a Path,
}

impl<'a> WorktreePaths<'a> {
    /// The two paths of one worktree, named so a caller cannot swap them.
    pub fn new(path: &'a Path, repository: &'a Path) -> Self {
        Self { path, repository }
    }
}

/// The four mounts of spec item 1 and the agent directory of spec item 2, in the order the spec lists
/// them.
///
/// A struct rather than a `Vec<Mount>` so a caller cannot drop one: all four git mounts are the isolation,
/// and three of them without the fourth is a weaker thing than the spec describes. The fifth is that story's:
/// pi's own directory, which is not an isolation rule but the place pi keeps its configuration. The sixth is the
/// helper's: this binary, mounted read-only at its own path, because a session's terminal is owned by a subcommand
/// of the server rather than by a second artifact (ADR-0136).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mounts {
    /// `<worktree>:/work`: the agent's files, writable, at a fresh path.
    pub worktree: Mount,
    /// `<project>/.git:<project>/.git`: objects, refs, logs and `worktrees/<id>`, writable.
    pub git_dir: Mount,
    /// `<project>/.git/hooks:<project>/.git/hooks:ro`: what could run a program on the host.
    pub hooks: Mount,
    /// `<project>/.git/config:<project>/.git/config:ro`: the same, by another route.
    pub config: Mount,
    /// `<data>/sessions/<id>/pi-home` at its own path: pi's configuration, writable (spec item 2).
    ///
    /// Writable because pi writes into it (`auth.json`, `models-store.json` were both created by the first
    /// launch this was measured with), and at its own path rather than the spec's illustrative
    /// `/home/agent/.pi/agent` for the reason ADR-0035 gives about `--user`: the image decides its user, and
    /// Docker creates a missing mount *destination* as a root-owned directory the image's own user cannot
    /// write. `PI_CODING_AGENT_DIR` is the path's other half.
    pub agent: Mount,
    /// The running binary at its own path, read-only: the helper a session's terminal runs on.
    ///
    /// `holosmith pty` is this binary's subcommand, so the artifact a container needs is the release's own file and
    /// there is no second program to build, ship or version. Read-only because nothing in a session should be able to
    /// write the server's program; at its own path for ADR-0035's reason. The bind resolves to an **inode**, so a
    /// release replaced underneath a live session leaves that session's helper running the bytes it started with.
    pub helper: Mount,
}

impl Mounts {
    /// The mounts for the session whose worktree is `worktree`, whose agent directory is `home`, and whose helper is
    /// the binary at `binary`.
    ///
    /// The paths are the worktree's own ([`WorktreePaths`]), so the naming rule lives in one place: this
    /// function derives nothing and decides nothing — the binary's path is [`session_helper_path`]'s (or a test's),
    /// taken as a parameter.
    pub fn of(worktree: &WorktreePaths<'_>, home: PathBuf, binary: &Path) -> Self {
        let git_dir = worktree.repository.join(".git");
        Self {
            worktree: Mount {
                host: worktree.path.to_path_buf(),
                at: PathBuf::from(WORKDIR),
                read_only: false,
                source: Source::Directory,
            },
            git_dir: Mount {
                host: git_dir.clone(),
                at: git_dir.clone(),
                read_only: false,
                source: Source::Directory,
            },
            hooks: Mount {
                host: git_dir.join("hooks"),
                at: git_dir.join("hooks"),
                read_only: true,
                source: Source::Directory,
            },
            config: Mount {
                host: git_dir.join("config"),
                at: git_dir.join("config"),
                read_only: true,
                source: Source::File,
            },
            agent: Mount {
                host: home.clone(),
                at: home,
                read_only: false,
                source: Source::Directory,
            },
            helper: Mount {
                host: binary.to_path_buf(),
                at: binary.to_path_buf(),
                read_only: true,
                source: Source::File,
            },
        }
    }

    /// Every mount, in the spec's order — the order they are passed to `docker run`, and the order a
    /// diagnostic lists them in.
    pub fn all(&self) -> [&Mount; 6] {
        [
            &self.worktree,
            &self.git_dir,
            &self.hooks,
            &self.config,
            &self.agent,
            &self.helper,
        ]
    }

    /// The `-v` arguments, two per mount.
    pub fn arguments(&self) -> Vec<String> {
        let mut arguments = Vec::with_capacity(12);
        for mount in self.all() {
            arguments.push("-v".to_string());
            arguments.push(mount.argument());
        }
        arguments
    }

    /// Whether every source is on disk and of the kind its mount needs.
    ///
    /// `docker run -v` creates a missing source as an empty directory, so asking first is the difference
    /// between "the session has no worktree" and a container that quietly mounts nothing. The answer is
    /// the whole list of what is wrong, not the first, because a broken projects root is usually broken
    /// in more than one place and the operator should fix it in one edit.
    pub fn check(&self) -> Result<(), Unmountable> {
        let mut problems = Vec::new();
        for mount in self.all() {
            if !mount.host.exists() {
                problems.push(format!("{} is not there", mount.host.display()));
            } else if !mount.source.holds(&mount.host) {
                problems.push(format!(
                    "{} is not a {}",
                    mount.host.display(),
                    mount.source.describe()
                ));
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(Unmountable { problems })
        }
    }
}

/// One or more mount sources that are not what the mounts need.
///
/// Named for what it is rather than for the commonest cause: a source can be *missing* or of the *wrong
/// kind* (a `.git` that is a file, a `.git/config` that is a directory), and both make the same four mounts
/// unmountable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unmountable {
    problems: Vec<String>,
}

impl fmt::Display for Unmountable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the worktree cannot be mounted: {}",
            self.problems.join("; ")
        )
    }
}

impl std::error::Error for Unmountable {}
