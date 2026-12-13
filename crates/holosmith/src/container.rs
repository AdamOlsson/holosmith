//! The session's container: the mounts and the hardening flags, in one value.
//!
//! Spec item 1 names the mounts and says why they are shaped the way they are, and V1 is the check that
//! they actually behave that way. This module is that list as data — a [`Mounts`] value built from the
//! machine's projects root and the session's id — plus the [`SessionContainer`] that turns it into a
//! `docker run` argument vector. Nothing here talks to the daemon: the container step runs it,
//!  adds the session's network, and [`crate::preflight`] already said whether the daemon answers.
//!
//! ```text
//! -v <worktree>:/work
//! -v <project>/.git:<project>/.git
//! -v <project>/.git/hooks:<project>/.git/hooks:ro
//! -v <project>/.git/config:<project>/.git/config:ro
//! ```
//!
//! **The host path and the container path are the same string, and that identity is load-bearing.** A
//! worktree's `.git` is a *file* holding `gitdir: <absolute path>`, and that path is
//! `<project>/.git/worktrees/<id>` on the host. Mount the repository anywhere else and git inside the
//! container looks at a directory that is not mounted — the session appears to have no repository, or
//! worse, git resolves a `gitdir` that another mount happens to answer. So `/work` is the one exception:
//! it is a fresh path in the container, and the worktree's `gitdir` still points at the host path, which
//! is mounted at that same path.
//!
//! **Why the two read-only mounts are two mounts.** `.git/hooks` and `.git/config` are what let a
//! repository run a program on the host: hooks by definition, and config through `core.fsmonitor`,
//! `core.sshCommand`, aliases and credential helpers. Mounting the smaller paths read-only *stacked on
//! top of* the writable `.git` is what makes them unwritable while `objects`, `refs`, `logs` and
//! `worktrees/<id>` stay writable — which is what `git commit` needs. V1 measured that this works
//! (ADR-0035): the writes fail with `Read-only file system`, renaming the mount point fails with
//! `Device or resource busy`, and `commit`/`branch`/`worktree list` all answer.
//!
//! **A mount whose host path is missing is not a mount.** `docker run -v` *creates* a missing source as
//! an empty root-owned directory, so a typo in the projects root would give the agent an empty `/work` and
//! a `.git` that is not the repository — silently. [`Mounts::check`] is the question that rules that out,
//! and it is asked before the container is created.
//!
//! **One command can run in the same shape without a session.** `holosmith image run <project> -- <cmd>` is
//! [`ImageRun`], which takes the shared [`SessionShape`] and adds `--network none`, one writable mount at
//! `/work` and the command instead of pi — so a project's CI gets a session's hardening, limits and identity
//! from the same value a session's container does, rather than from a hand-written copy of its flags.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::config::{Config, LinearMcp};
use crate::docker::Docker;
use crate::sessions::Session;
use crate::worktree::Worktree;

/// Where the session's worktree is mounted: the directory the agent edits (spec item 1).
pub const WORKDIR: &str = "/work";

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

/// The egress proxy's container (spec item 2).
///
/// One per machine, not one per session: it is attached to the machine's `egress` network and, per session,
/// to that session's own network ([`PROXY_ALIAS`] is how a container finds it). The name is item 10's
/// (`hs_egress`) because `uninstall` and `doctor` both have to find it by name.
pub const PROXY_NAME: &str = "hs_egress";

/// The name a session's container resolves the egress proxy by (spec item 2's `http://egress-proxy:3128`).
///
/// A **network alias**, not a container name: the proxy is joined to a session's network with
/// `docker network connect --alias`, and Docker's embedded DNS answers a container's name and its aliases on
/// the networks the asker shares with it. Nothing resolves outside the session's own networks, which is the
/// other half of "resolve nothing externally".
pub const PROXY_ALIAS: &str = "egress-proxy";

/// The variable a session's container finds the proxy in, and the only route out it has (spec item 2).
pub const PROXY_ENV: &str = "HTTPS_PROXY";

/// How long starting the proxy container may take before the boot gives up on it.
///
/// A **bound on the startup path**, for the reason [`crate::selftest::PROBE_TIMEOUT`] is one and
/// [`crate::docker`]'s bounded calls exist: a `docker run` that has to pull the image, or a daemon that accepts
/// the request and then wedges, must not keep the control listener from binding — that listener is the one
/// screen an operator needs in order to see what is wrong. Generous, because a first run on a slow machine
/// unpacks an image.
pub const PROXY_START_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);

/// The value [`PROXY_ENV`] carries for a session: `http://<id>@egress-proxy:3128`.
///
/// The session id is the proxy's **username**, which is how a request is attributed to a session (item 2), and
/// the password is empty — nothing checks it, and a secret in an environment variable is exactly what item 2
/// forbids. `NO_PROXY=key-proxy,mcp-proxy` ([`crate::agent::ENVIRONMENT`]) keeps both proxy aliases off this route:
/// the key proxy is what makes a model work, not this one, and a session's MCP url is plaintext on its own network,
/// which no proxy variable should be offered the chance to rewrite (ADR-0100).
pub fn proxy_url(session_id: &str) -> String {
    format!("http://{session_id}@{PROXY_ALIAS}:{}", crate::egress::PORT)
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
/// container ([`GIT_CONFIG_FILE`]), and [`crate::merge`] passes it as `-c user.name=… -c user.email=…` on the commit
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

/// A session's private network: `agents_<id>`, with this run's network prefix in front of it.
///
/// The prefix is a value rather than a constant because the **smoke run** (item 10 step 2) must not touch the
/// machine's own names: a machine with `network_prefix = "smoke_"` names it `smoke_agents_<id>`. It is passed in
/// rather than read from a global so that the name a container joins and the name the reconcile sweeps are composed
/// by the same function — the sweep compares with `strip_prefix` ([`crate::reconcile`]), so a name built any other
/// way is a session the next boot takes away.
pub fn network_name(prefix: &str, session_id: &str) -> String {
    format!("{prefix}{NETWORK_PREFIX}{session_id}")
}

/// A session's container: `s_<id>`, with this run's container prefix in front of it.
///
/// The twin of [`network_name`] and named for the same reason: [`crate::container::NAME_PREFIX`] alone is the
/// build's half of the name, and a caller that spells the other half itself is a caller that can drift from the
/// reconcile's reader.
pub fn container_name(prefix: &str, session_id: &str) -> String {
    format!("{prefix}{NAME_PREFIX}{session_id}")
}

/// The prefix a run's container names carry, for the **listing and stripping** a sweep does.
///
/// [`container_name`] composes one name; the reconcile does the other direction, and the two must be the same string:
/// Docker's `name=` filter is a **substring** match, so the listing is wider than the rule (`s_` also answers
/// `smoke_s_<id>`), and `session_id_of`'s `strip_prefix` is what decides. One function so a run cannot list with one
/// composition and strip with another — which would either miss its own leftovers or take somebody else's container.
pub fn container_listing_prefix(container_prefix: &str) -> String {
    format!("{container_prefix}{NAME_PREFIX}")
}

/// The same for the networks: [`network_name`]'s prefix, `network_prefix` + `agents_`.
pub fn network_listing_prefix(network_prefix: &str) -> String {
    format!("{network_prefix}{NETWORK_PREFIX}")
}

/// The egress proxy's container for a run whose container prefix is `prefix`: `hs_egress`, or `smoke_hs_egress`.
///
/// Prefixed for the same reason the session's names are, and it is not cosmetic: a boot `rm -f`s every proxy and
/// starts them again from **its own** config (the key proxy mounts *its* key store), so an unprefixed smoke run
/// would replace the machine's live key proxy with one holding an empty store and drop the egress proxy's per-session
/// network joins. With the prefix, the smoke run owns containers of its own and removes them when it is done.
pub fn proxy_name(prefix: &str) -> String {
    format!("{prefix}{PROXY_NAME}")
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
    /// The paths are the worktree's own ([`Worktree`]), so the naming rule lives in one place: this
    /// function derives nothing and decides nothing — the binary's path is [`crate::pty::binary_path`]'s, taken as a
    /// parameter so a test can name its own file.
    pub fn of(worktree: &Worktree, home: PathBuf, binary: &Path) -> Self {
        let git_dir = worktree.repository.join(".git");
        Self {
            worktree: Mount {
                host: worktree.path.clone(),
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

/// What one container may use, from the config (the story's "resource limits" line in the spec's
/// *Known and accepted risks* table, which is where the container's limits actually live).
///
/// Three integers rather than a struct of Docker's own strings: `--cpus 2` and `--memory 4096m` are
/// spellings of a number, and a config `Kind` has no decimal — asking an operator to write `"2.0"` would
/// be a string this build then has to parse and refuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// `--cpus`. A whole number of CPUs: a fractional share is a tuning decision this system does not
    /// need to express, and Docker accepts the integer form.
    pub cpus: u32,
    /// `--memory`, in mebibytes as Docker spells `m`.
    pub memory_mb: u64,
    /// `--pids-limit`: how many processes the container may have. A fork bomb is a fork bomb even with
    /// `--cap-drop ALL`, and this is the one limit that bounds it.
    pub pids: u64,
}

impl Default for Limits {
    /// The documented defaults (the config's three `container_*` keys, and the spec's *Known and accepted risks*
    /// table's "resource limits").
    fn default() -> Self {
        Self {
            cpus: 2,
            memory_mb: 4096,
            pids: 512,
        }
    }
}

/// The machine's container settings: everything a container needs that is not the session itself.
///
/// One value so the backend takes one argument rather than seven, and so there is exactly one place that
/// knows where the projects root, the data root, the image, the daemon's address, the limits and the agent's
/// own environment come from ([`Self::of`]). Tests build one with [`Self::at`], which names both roots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerSettings {
    /// The machine's projects root: `<projects>/.worktrees/<id>` and `<projects>/<project>` hang off it.
    pub projects_root: PathBuf,
    /// The machine's data root: `<data>/sessions/<id>/pi-home` is the agent's directory, which is
    /// a mount source, and `<data>/sessions/<id>/session.log` is where the launch line goes.
    ///
    /// It has to be a path the **daemon** can see, because that directory is bind-mounted into the
    /// container: a data root on a tmpfs the daemon does not share gives the agent an empty directory and no
    /// error (the same fact ADR-0035 records for the projects root).
    pub data_root: PathBuf,
    /// The base image's tag: `base_image`, Holosmith's own image or one a machine named. A session runs it when its
    /// project carries no recipe of its own, and a project's own recipe extends it ([`crate::projectimage`]).
    pub image: String,
    /// The daemon's address, as `docker -H` takes it; `None` is the CLI's own default.
    pub docker_host: Option<String>,
    pub limits: Limits,
    /// The prefix in front of every session container name (`container_prefix`). Empty on a normal machine.
    pub container_prefix: String,
    /// The prefix in front of every session network name (`network_prefix`). Empty on a normal machine.
    pub network_prefix: String,
    /// How much of Linear the session's agent is configured with, from `[linear] mcp`.
    ///
    /// The backend writes `pi-home/mcp.json` from it on every start and removes the file when it is `off`
    /// ([`crate::mcpproxy::client_config`]), which is why the mode is a setting a container's start reads rather
    /// than a value the file's writer asks for again (ADR-0100).
    pub mcp: LinearMcp,
    /// The agent's own deadlines, from the config's `[agent]` section.
    ///
    /// The backend renders them into `pi-home/extensions/subagent/config.json` on every start where the delegation
    /// extension reads them ([`crate::agent::subagent_config`]). A setting rather than a constant because a
    /// delegated piece of work may reasonably take longer than an hour on one machine and not on another, and every
    /// session on a machine is configured the same way. It is `agent_config` rather than `agent` because
    /// [`Mounts::agent`] is already named for the agent **directory** a session's container mounts.
    pub agent_config: crate::config::Agent,
}

impl ContainerSettings {
    /// The settings for a machine whose two roots are `projects_root` and `data_root`, everything else
    /// default.
    ///
    /// Both roots are arguments rather than defaults: the config's default data root is `<root>/data`,
    /// and a test that built a machine from the defaults would create a directory a real deployment owns.
    /// The numbers come from [`Config::default`] rather than from a second copy, so a test that builds a
    /// machine this way is testing the same limits a served one would use.
    pub fn at(projects_root: impl Into<PathBuf>, data_root: impl Into<PathBuf>) -> Self {
        let mut settings = Self::of(&Config::default());
        settings.projects_root = projects_root.into();
        settings.data_root = data_root.into();
        settings
    }

    /// The same settings on another projects root, for a test that builds its own.
    pub fn with_projects_root(mut self, projects_root: impl Into<PathBuf>) -> Self {
        self.projects_root = projects_root.into();
        self
    }

    /// The machine's settings as the config file spells them.
    pub fn of(config: &Config) -> Self {
        Self {
            projects_root: config.projects_root.clone(),
            data_root: config.data_root.clone(),
            image: config.base_image.clone(),
            docker_host: config.docker_host.clone(),
            limits: Limits {
                cpus: config.container_cpus,
                memory_mb: config.container_memory_mb,
                pids: config.container_pids,
            },
            container_prefix: config.container_prefix.clone(),
            network_prefix: config.network_prefix.clone(),
            mcp: config.linear.mcp,
            agent_config: config.agent.clone(),
        }
    }

    /// The `docker` CLI pointed at this machine's daemon.
    pub fn docker(&self) -> Docker {
        Docker::new(self.docker_host.clone())
    }
}

/// One path's owner, as `(uid, gid)`, or `None` when it cannot be read.
///
/// One function for the containers that name an identity — a session's, and both keyed proxies, which read it from the
/// key store's file — because "who owns the thing the container must write" is one question (ADR-0087).
pub(crate) fn owner_of(path: &Path) -> Option<(u32, u32)> {
    let metadata = std::fs::metadata(path).ok()?;
    use std::os::unix::fs::MetadataExt as _;
    Some((metadata.uid(), metadata.gid()))
}

/// The flags a container has because it is a session's: its lifecycle, its hardening, its limits and its identity.
///
/// Two callers pass them: [`SessionContainer::run_args`], which interleaves its own name, network, environment and
/// mounts, and [`ImageRun::run_args`], which passes the shared blocks in a row. The blocks are four rather than one
/// list so each caller can put its own flags where they belong without either of them spelling a shared flag
/// itself — a session's name follows its lifecycle flags and precedes the hardening. **A second place that spells
/// `--cap-drop ALL` is a place to forget it**, which is why `holosmith image run` reproduces a session's shape
/// through this value rather than through a copy of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionShape {
    pub limits: Limits,
    /// The uid and gid the container runs as: **the data root's owner**, read from the tree rather than assumed.
    ///
    /// ADR-0087. The image's own user is its base's `node` (uid 1000) and the machine's service user is a system
    /// account, so the two numbers do not meet — and a container that is not the worktree's owner cannot write a
    /// file in it. The identity that must match is the one that owns the tree, and the directory every session
    /// writes under is the data root, so its metadata is the read. `None` when it cannot be read (a test's fake
    /// settings, a tree not made yet), which leaves the image's own user: the same fallback the key proxy has.
    pub user: Option<(u32, u32)>,
}

impl SessionShape {
    /// The shape for a machine whose data root is `data_root` and whose limits are `limits`.
    ///
    /// The identity is [`owner_of`]'s read of the data root, so a session's container and one `image run` on the
    /// same machine name the same uid (ADR-0087).
    pub fn of(data_root: &Path, limits: Limits) -> Self {
        Self {
            limits,
            user: owner_of(data_root),
        }
    }

    /// `-i --rm --init`: attached, removed when it exits, and with a reaping init as pid 1.
    ///
    /// `-i` and not `-t`: the server holds this process's stdio and its exit code, and a terminal is not the CLI's to
    /// attach — Docker refuses one to a caller that has none, and the terminal a session draws into is the helper's,
    /// inside the container (ADR-0137).
    pub fn lifecycle(&self) -> Vec<String> {
        ["-i", "--rm", "--init"].map(str::to_string).to_vec()
    }

    /// The four list entries of spec item 1's third bullet that no mount can express, and the working directory.
    ///
    /// A dropped capability set is what makes remount and unmount impossible, and `no-new-privileges` is what
    /// keeps a setuid binary in the worktree from getting one back.
    pub fn hardening(&self) -> Vec<String> {
        [
            "--cap-drop",
            "ALL",
            "--security-opt",
            "no-new-privileges",
            "--workdir",
            WORKDIR,
        ]
        .map(str::to_string)
        .to_vec()
    }

    /// The three limits: a runaway agent is bounded in CPU, memory and processes, so "it cannot take the machine
    /// down" is a kernel fact rather than a hope.
    pub fn limit_flags(&self) -> Vec<String> {
        vec![
            "--cpus".to_string(),
            self.limits.cpus.to_string(),
            "--memory".to_string(),
            format!("{}m", self.limits.memory_mb),
            "--pids-limit".to_string(),
            self.limits.pids.to_string(),
        ]
    }

    /// `--user <uid>:<gid>`, or nothing when the tree named no owner and the image's own user runs it.
    pub fn identity(&self) -> Vec<String> {
        match self.user {
            Some((uid, gid)) => vec!["--user".to_string(), format!("{uid}:{gid}")],
            None => Vec::new(),
        }
    }

    /// Every shared flag, in the order a caller passes them when it has no flags of its own between them.
    pub fn arguments(&self) -> Vec<String> {
        let mut arguments = self.lifecycle();
        arguments.extend(self.hardening());
        arguments.extend(self.limit_flags());
        arguments.extend(self.identity());
        arguments
    }
}

/// One session's container: the image it runs, the name it takes, and how it is mounted.
///
///  added the lifecycle flags (`--rm`, `-i`, `--init`), the network and the limits; turns the
/// container into the agent, so the run vector also carries pi's five environment variables and the
/// command itself. This story's half is one builder on purpose: a second place that spells `--cap-drop ALL`
/// or the launch command would be a place to forget it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionContainer {
    /// The image this container runs: `hs-<project>:<digest>` when the project carries a recipe, and the base
    /// image's tag when it does not ([`crate::projectimage::resolve`]).
    pub image: String,
    /// `s_<id>`: how the container is named, and how finds a leftover one.
    pub name: String,
    /// The session id, as `HS_SESSION_ID` carries it and as the name carries it.
    pub session_id: String,
    /// `agents_<id>`: the private network this container joins, and the only one it joins.
    pub network: String,
    /// `<data>/sessions/<id>/pi-home`: pi's own directory, as `PI_CODING_AGENT_DIR` carries it.
    pub home: PathBuf,
    /// The model the row chose, as `--model` carries it.
    pub model: String,
    /// The thinking level the row chose, as `--thinking` carries it.
    pub thinking: String,
    pub mounts: Mounts,
    /// The lifecycle, hardening, limits and identity every session's container shares ([`SessionShape`]).
    pub shape: SessionShape,
}

impl SessionContainer {
    /// The container for `session`, in the machine `settings` describe.
    ///
    /// The mounts are derived from the session row's project and id, never read back from its
    /// `worktree` column: the naming rule has one home, and a row written by an older binary would
    /// otherwise decide where the container's files are. The agent directory is the one mount the row
    /// does not name at all: it is `<data>/sessions/<id>/pi-home` by construction ([`crate::agent::home`]).
    ///
    /// **The image is the project's, resolved here** ([`crate::projectimage::resolve`]): `hs-<project>:<digest>`
    /// when the project carries the recipe its own `holosmith.toml` names (`docker/Dockerfile` by default), and the
    /// base image's tag when it carries none. `Err` is a recipe that cannot become an image — not a file, empty,
    /// unreadable, or a project name Docker cannot spell — and it is the same refusal the create answers before the
    /// row exists, so the sentence is one sentence.
    ///
    /// The helper is the running binary: [`Self::of_named`] is where that is decided, and it is the only way to name
    /// another one.
    pub fn of(
        settings: &ContainerSettings,
        session: &Session,
    ) -> Result<Self, crate::projectimage::Unusable> {
        Self::of_named(settings, session, &crate::pty::binary_path())
    }

    /// The container for `session` whose helper is the binary at `helper`.
    ///
    /// [`Self::of`] is this with [`crate::pty::binary_path`] — the running binary, which is the release's own file and
    /// therefore what a session's container mounts (ADR-0136). **The seam exists for a test and for nothing else**: a
    /// test process's `current_exe` is the test harness rather than this program, so a test that launches a real
    /// session has to name the file the container should run — the artifact `scripts/build.sh` writes, or a stand-in
    /// that keeps the container alive. Production calls [`Self::of`], and there is still one derivation of the
    /// default: `pty::binary_path()`, in one place.
    pub fn of_named(
        settings: &ContainerSettings,
        session: &Session,
        helper: &Path,
    ) -> Result<Self, crate::projectimage::Unusable> {
        let worktree = Worktree::of(&settings.projects_root, &session.project, &session.id);
        let home = crate::agent::home(&settings.data_root, &session.id);
        let resolved = crate::projectimage::resolve(
            &crate::worktree::repository_of(&settings.projects_root, &session.project),
            &session.project,
            &settings.image,
        )?;
        Ok(Self {
            image: resolved.image,
            name: container_name(&settings.container_prefix, &session.id),
            session_id: session.id.clone(),
            network: network_name(&settings.network_prefix, &session.id),
            home: home.clone(),
            model: session.model.clone(),
            thinking: session.thinking.clone(),
            mounts: Mounts::of(&worktree, home, helper),
            shape: SessionShape::of(&settings.data_root, settings.limits),
        })
    }

    /// The `docker run` arguments, from `run` to the last of the agent's own arguments.
    ///
    /// Everything up to the image is a flag, so the image is the first non-flag argument and whatever runs
    /// inside the container follows it. The vector is **attached** (`-i`, no `--detach`): the server holds
    /// this process's stdin and stdout, which is pi's RPC channel, and its exit code, which is what
    /// [`crate::exit`] classifies (ADR-0036's "until ").
    ///
    /// `--user` is the **data root's owner** when that can be read, and the image's own user otherwise.
    ///
    /// ADR-0087 replaces ADR-0035's "the image's user is the host's user": that held only while every uid on the
    /// machine was 1000, and the install now runs `serve` as a system account. The property that matters is
    /// unchanged — a worktree the host can commit to — and it is a measurement of the tree rather than a guess about
    /// the base image. The non-root requirement is still asserted separately: `id -u` in the container is not `0`.
    ///
    /// `subagents` is [`crate::agent::subagents_in`]'s answer for `self.image`, and it is a parameter rather than a
    /// field for the reason the answer is not this value's: it is a `docker run` away, the backend asks it once per
    /// image per process, and a caller that had to remember to set a field is a caller that could silently launch
    /// without the delegation extension.
    pub fn run_args(&self, subagents: bool) -> Vec<String> {
        let mut arguments = vec!["run".to_string()];
        arguments.extend(self.shape.lifecycle());
        arguments.push("--name".to_string());
        arguments.push(self.name.clone());
        arguments.push("--network".to_string());
        arguments.push(self.network.clone());
        arguments.extend(self.shape.hardening());
        arguments.push("--env".to_string());
        arguments.push(format!("{SESSION_ID_ENV}={}", self.session_id));
        arguments.extend(self.shape.limit_flags());
        // The identity, when the tree named one: the container is the owner of the data root, which is the user
        // `serve` runs as — so a file the agent writes is a file the host can commit (ADR-0087).
        arguments.extend(self.shape.identity());
        // pi's environment (spec item 2): its own directory, and the four switches that keep it from
        // refreshing anything, checking for a release, sending telemetry, or sending a provider call
        // through the egress proxy that is not there yet.
        arguments.push("--env".to_string());
        arguments.push(format!("PI_CODING_AGENT_DIR={}", self.home.display()));
        // The terminal's own environment variable, and it is not one of the agent's four switches: a container started
        // without a local terminal is given `TERM` empty (measured: `docker run --rm --entrypoint sh <image> -c 'echo
        // "$TERM"'` answers nothing), while the pty the helper allocates is a terminal a full-screen program draws
        // into — and pi's screen is one. `xterm-256color` is what the image's terminfo knows (`infocmp` answers); the
        // launch line stays free of it, because it is neither a secret nor the operator's choice.
        arguments.push("--env".to_string());
        arguments.push(format!("{TERM_ENV}={TERM_VALUE}"));
        // The commit author (ADR-0103), here rather than among the four switches below because it carries a path
        // the way `PI_CODING_AGENT_DIR` does, and the file it names lives in that directory. It is not a switch:
        // it is where git reads its global config, which is what a plain `git commit` in the container needs.
        arguments.push("--env".to_string());
        arguments.push(format!(
            "{GIT_CONFIG_ENV}={}",
            self.home.join(GIT_CONFIG_FILE).display()
        ));
        for (name, value) in crate::agent::ENVIRONMENT {
            arguments.push("--env".to_string());
            arguments.push(format!("{name}={value}"));
        }
        // The only route out (spec item 2): the proxy's address and this session's id as its username. Item 2's
        // environment is advisory, which is why the enforcement is `--internal` plus the proxy's own attach —
        // but a client that does not *know* the proxy's address reaches nothing at all, so this is what makes
        // an allow-listed download work while a direct one fails.
        arguments.push("--env".to_string());
        arguments.push(format!("{PROXY_ENV}={}", proxy_url(&self.session_id)));
        arguments.extend(self.mounts.arguments());
        arguments.push(self.image.clone());
        // What runs in the container: the helper at the path its read-only mount binds, then pi on the terminal it
        // owns, then the row's two choices as pi's own flags — measured in `pi-agent:local` with `PI_OFFLINE=1`, a pi
        // started with neither resolves no model, and the real values when they are on the line. One function spells
        // it, so a second place cannot disagree about the subcommand, the protocol or the `--`.
        arguments.extend(crate::agent::command(
            &self.mounts.helper.at,
            &self.model,
            &self.thinking,
            subagents,
        ));
        arguments
    }
}

/// One `holosmith image run`: a project's image, the one directory it mounts, and the command.
///
/// It is [`SessionContainer`]'s shape without the session. The hardening, the lifecycle, the limits and the
/// identity come from the same [`SessionShape`] a session's vector does; what differs is what a session's own
/// half gives: `--network none` instead of a private `agents_<id>` network, one writable mount at [`WORKDIR`]
/// instead of the six a session has, and a command instead of pi. Nothing here names a session, a row or an
/// event: it is the argument vector for one `docker run`, and a project's CI can check its image with it
/// without a model and a provider key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageRun {
    /// The image the project's sessions run, from [`crate::projectimage::resolve`].
    pub image: String,
    /// The directory mounted writable at [`WORKDIR`]: the project's checkout, or `--work`'s directory.
    pub work: PathBuf,
    /// What runs inside the container, after the image.
    pub command: Vec<String>,
    pub shape: SessionShape,
}

impl ImageRun {
    /// The `docker run` arguments, from `run` to the command's last word.
    ///
    /// **`--network none`, not a session's `agents_<id>` one.** A session's network exists so the key and egress
    /// proxies are the only routes out; a CI run has no proxy to reach and no model to call, and `none` is the
    /// stronger statement of the same fact. The one mount is the work directory, writable: a session's git mounts
    /// and its pi-home are a session's.
    pub fn run_args(&self) -> Vec<String> {
        let mut arguments = vec!["run".to_string()];
        arguments.extend(self.shape.arguments());
        arguments.push("--network".to_string());
        arguments.push("none".to_string());
        arguments.push("-v".to_string());
        arguments.push(
            Mount {
                host: self.work.clone(),
                at: PathBuf::from(WORKDIR),
                read_only: false,
                source: Source::Directory,
            }
            .argument(),
        );
        arguments.push(self.image.clone());
        arguments.extend(self.command.iter().cloned());
        arguments
    }
}

/// The egress proxy's container: the machine's one route out, as a `docker run` vector (spec item 2).
///
/// Three things about it are load-bearing and easy to lose:
///
/// * **It is not per session.** One container, attached to the machine's `egress` network and, per session,
///   to that session's own network — the second half of "a container's only route out".
///   [`crate::docker::Docker::join_network`] is what joins them, and the network's *alias* is what makes
///   `egress-proxy` resolve.
/// * **It is detached with a restart policy**, unlike a session's container: it has no stdio to hold and no
///   exit to classify, and `unless-stopped` is the spec's own word. `--rm` and `--restart` conflict, so a
///   restart policy means a stopped proxy leaves its name behind — the next start's `rm -f` is what clears it.
/// * **It runs the proxy image** — `holosmith-proxy:<version>`, built by the deploy's images phase from the
///   Dockerfile embedded in this binary ([`crate::images`]). Nothing of the host's is mounted and nothing is
///   passed as an entrypoint beyond the image's own: the binary inside the image *is* this release's, which is
///   what item 1's identity rule asks for and what stops a running proxy from being a different build than the
///   server that started it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressProxy {
    /// The image the container runs, from [`crate::images::proxy_image`].
    pub image: String,
    /// Its container name: `hs_egress`, with this run's container prefix in front of it ([`proxy_name`]).
    pub name: String,
    /// The domains a tunnel may target, from `[egress] allow`.
    pub allow: Vec<String>,
}

impl EgressProxy {
    /// The machine's proxy: the image's name and the config's allow-list.
    ///
    /// Built from the **config**, not from [`ContainerSettings`]: the proxy is the machine's container, not a
    /// session's — it has no session, no mounts and no limits of its own. Nothing here can fail: the image name
    /// is this binary's own version and the allow-list has a default, so a missing image is the daemon's answer
    /// to `docker run` and an absent one is the daemon's answer to `docker image inspect`.
    pub fn of(config: &Config) -> Self {
        Self {
            image: crate::images::proxy_image(),
            name: proxy_name(&config.container_prefix),
            allow: config.egress.allow.clone(),
        }
    }

    /// The `docker run` arguments, from `run` to the last `--allow`.
    ///
    /// `--entrypoint` rather than relying on the image's: the image's own entrypoint is the same path, but the
    /// flag is what makes the command tail below the proxy's subcommand rather than an argument to whatever the
    /// base's entrypoint is. `--cap-drop ALL` and `no-new-privileges` are here for the same reason they are on a
    /// session's container — a proxy that can open a raw socket is a proxy that is not a proxy — and it needs no
    /// mount of the data root, the projects root or the daemon's socket.
    pub fn run_args(&self) -> Vec<String> {
        let mut arguments = vec![
            "run".to_string(),
            // Detached: nothing reads this container's stdio. `--rm` cannot be passed with `--restart`.
            "--detach".to_string(),
            "--name".to_string(),
            self.name.clone(),
            "--network".to_string(),
            crate::docker::EGRESS_NETWORK.to_string(),
            "--restart".to_string(),
            "unless-stopped".to_string(),
            "--cap-drop".to_string(),
            "ALL".to_string(),
            "--security-opt".to_string(),
            "no-new-privileges".to_string(),
            "--entrypoint".to_string(),
            crate::images::BINARY_IN_IMAGE.to_string(),
            self.image.clone(),
            "proxy".to_string(),
            "egress".to_string(),
            "--listen".to_string(),
            format!("0.0.0.0:{}", crate::egress::PORT),
        ];
        for domain in &self.allow {
            arguments.push("--allow".to_string());
            arguments.push(domain.clone());
        }
        arguments
    }
}

/// The directory a key-swapping proxy container mounts: `keys`'s parent.
///
/// **The directory, not the file.** [`crate::key::Store`] writes `keys.toml` by temp-file-and-rename, because the file
/// must never be observable half-written; a *file* bind mount pins the inode, so a container started before the first
/// create would go on reading the file as it was at mount time. Every session's dummy is written by that rename, so a
/// file mount makes the proxy answer `bad-key` for every session that was created after it started — which is all of
/// them. The V3 run measured exactly that (`session=- … status=bad-key`); a directory mount resolves `keys.toml` at
/// read time, so a rename inside it is visible.
pub(crate) fn secrets_directory(keys: &Path) -> PathBuf {
    // `parent` answers `Some("")` for a bare filename, so the empty case is the one that needs the fallback.
    keys.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| keys.to_path_buf(), Path::to_path_buf)
}

/// The `docker run` arguments the two key-swapping proxies share: detached, on the machine's `egress` network under
/// `alias`, restarting, unprivileged, run as the key store's owner with the store's directory mounted read-only.
///
/// One function because the two containers differ in their name, their alias and the subcommand they run, and every
/// other flag is load-bearing in the same way: a second spelling of `--cap-drop ALL` would be a place to forget it, and
/// a second spelling of the mount would be a place to mount the file instead of its directory.
pub(crate) fn keyed_proxy_arguments(name: &str, alias: &str, keys: &Path) -> Vec<String> {
    let mount = secrets_directory(keys).display().to_string();
    let mut arguments = vec![
        "run".to_string(),
        "--detach".to_string(),
        "--name".to_string(),
        name.to_string(),
        "--network".to_string(),
        crate::docker::EGRESS_NETWORK.to_string(),
        "--network-alias".to_string(),
        alias.to_string(),
        "--restart".to_string(),
        "unless-stopped".to_string(),
        "--cap-drop".to_string(),
        "ALL".to_string(),
        "--security-opt".to_string(),
        "no-new-privileges".to_string(),
    ];
    // **Run as the key store's owner.** The store is a 0700 directory and a 0600 file belonging to the user `serve`
    // (or `server deploy`) runs as, and `--cap-drop ALL` takes `DAC_OVERRIDE` with everything else: a container running
    // as uid 0 without that capability cannot read a file owned by the machine's user. It then fails to prepare the
    // store it can see, exits 1, and `--restart unless-stopped` loops it — which is exactly what the first gate run
    // measured, because the image the proxies ran *before* that story happened to carry uid 1000 as its user. Taking
    // the owner from the file makes the identity a fact rather than an accident of the base image, and it is the same
    // rule a session's container follows (ADR-0035). No owner (a path that is not there yet) means no flag; the
    // starters refuse that case before they ask for this vector.
    if let Some((uid, gid)) = owner_of(keys) {
        arguments.push("--user".to_string());
        arguments.push(format!("{uid}:{gid}"));
    }
    arguments.extend([
        // The only mount of the key store anywhere in this build, and a directory for `secrets_directory`'s reason. A
        // session's container never names it.
        "-v".to_string(),
        format!("{mount}:{mount}:ro"),
    ]);
    arguments
}

/// The machine's key proxy container (spec item 2): one `hs_key`, on `egress`, joined to every
/// session network under the alias `key-proxy`.
///
/// It is the same shape as [`EgressProxy`] with two differences that are the story:
///
/// * **It mounts the key store's directory**, read-only, at its own host path: the file inside is written by
///   rename, so only a directory mount sees a new `keys.toml` ([`KeyProxy::mount`]). A session's container
///   mounts neither the directory nor the file: its `models.json` has a dummy key and no real one.
/// * **It accepts a plaintext request from pi and speaks TLS to the provider.** The TLS client is `openssl`
///   from the agent image; the artifact is static and has no TLS stack of its own. That is recorded in
///   ADR-0048 rather than hidden in a dependency.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyProxy {
    /// The image the container runs, from [`crate::images::proxy_image`].
    pub image: String,
    /// Its container name: `hs_key`, with this run's container prefix in front of it
    /// ([`crate::key::key_proxy_name`]).
    pub name: String,
    /// `<data>/secrets/keys.toml`, read by the proxy inside the container. What is mounted is its directory
    /// ([`KeyProxy::mount`]); this container is the only one that ever sees a real key.
    pub keys: PathBuf,
}

impl KeyProxy {
    /// The machine's key proxy: the proxy image's name and the key file's path.
    ///
    /// Nothing here can fail, for [`EgressProxy::of`]'s reason: the image name is this binary's own version and
    /// the key path is derived from the config.
    pub fn of(config: &Config) -> Self {
        Self {
            image: crate::images::proxy_image(),
            name: crate::key::key_proxy_name(&config.container_prefix),
            keys: config.secrets_path(),
        }
    }

    /// The directory the proxy container mounts: `keys`'s parent ([`secrets_directory`]).
    pub fn mount(&self) -> PathBuf {
        secrets_directory(&self.keys)
    }

    /// The `docker run` arguments, from `run` to the last `--keys`.
    pub fn run_args(&self) -> Vec<String> {
        let mut arguments =
            keyed_proxy_arguments(&self.name, crate::key::KEY_PROXY_ALIAS, &self.keys);
        arguments.extend([
            "--entrypoint".to_string(),
            crate::images::BINARY_IN_IMAGE.to_string(),
            self.image.clone(),
            "proxy".to_string(),
            "key".to_string(),
            "--listen".to_string(),
            format!("0.0.0.0:{}", crate::key::KEY_PROXY_PORT),
            "--keys".to_string(),
            self.keys.display().to_string(),
        ]);
        arguments
    }
}

/// The machine's MCP proxy container (ADR-0099): one `hs_mcp`, on `egress`, joined to a session's network under the
/// alias `mcp-proxy`.
///
/// [`KeyProxy`]'s shape — the same image, the same store mounted the same way, the same hardening — with one
/// difference that is the whole reason it exists: **it is joined by the file, not by the key proxy's unconditional
/// rule and not by the egress proxy's checkbox.** A model call must work with Internet access off, so `hs_key` is on
/// every session network; a session whose agent is configured with Linear may reach this one and nothing else by it,
/// so `hs_mcp` joins exactly the networks whose `[linear] mcp` is not `off`
/// (`DockerBackend::apply_mcp_proxy`, ADR-0157). What that gives a session is one host, at the endpoints of a constant
/// table, with the real key spent here and never in a mount.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpProxy {
    /// The image the container runs, from [`crate::images::proxy_image`].
    pub image: String,
    /// Its container name: `hs_mcp`, with this run's container prefix in front of it
    /// ([`crate::mcpproxy::mcp_proxy_name`]).
    pub name: String,
    /// `<data>/secrets/keys.toml`, read by the proxy inside the container. What is mounted is its directory
    /// ([`McpProxy::mount`]).
    pub keys: PathBuf,
}

impl McpProxy {
    /// The machine's MCP proxy: the proxy image's name and the key file's path.
    ///
    /// Nothing here can fail, for [`EgressProxy::of`]'s reason.
    pub fn of(config: &Config) -> Self {
        Self {
            image: crate::images::proxy_image(),
            name: crate::mcpproxy::mcp_proxy_name(&config.container_prefix),
            keys: config.secrets_path(),
        }
    }

    /// The directory the proxy container mounts: `keys`'s parent ([`secrets_directory`]).
    pub fn mount(&self) -> PathBuf {
        secrets_directory(&self.keys)
    }

    /// The `docker run` arguments, from `run` to the last `--keys`.
    pub fn run_args(&self) -> Vec<String> {
        let mut arguments =
            keyed_proxy_arguments(&self.name, crate::mcpproxy::MCP_PROXY_ALIAS, &self.keys);
        arguments.extend([
            "--entrypoint".to_string(),
            crate::images::BINARY_IN_IMAGE.to_string(),
            self.image.clone(),
            "proxy".to_string(),
            "mcp".to_string(),
            "--listen".to_string(),
            format!("0.0.0.0:{}", crate::mcpproxy::MCP_PROXY_PORT),
            "--keys".to_string(),
            self.keys.display().to_string(),
        ]);
        arguments
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::Status;

    fn session(project: &str, id: &str) -> Session {
        Session {
            id: id.to_string(),
            project: project.to_string(),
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

    fn settings() -> ContainerSettings {
        ContainerSettings {
            projects_root: PathBuf::from("/srv/holosmith/projects"),
            data_root: PathBuf::from("/var/lib/holosmith"),
            image: "agent-image:0.1.0".to_string(),
            docker_host: None,
            limits: Limits::default(),
            container_prefix: String::new(),
            network_prefix: String::new(),
            mcp: LinearMcp::Off,
            agent_config: crate::config::Agent::default(),
        }
    }

    fn container() -> SessionContainer {
        SessionContainer::of(&settings(), &session("holosmith", "0123456789abcdef"))
            .expect("a project with no recipe runs the base image")
    }

    /// the composition, in one place: the empty prefix is today's name byte for byte, and `smoke_` is the smoke
    /// run's. Six names, because a prefix that reached only some of them is exactly the bug the story cannot afford.
    #[test]
    fn a_prefix_is_composed_into_every_name_the_build_derives() {
        assert_eq!(
            container_name("", "0123456789abcdef"),
            "s_0123456789abcdef".to_string()
        );
        assert_eq!(
            network_name("", "0123456789abcdef"),
            "agents_0123456789abcdef".to_string()
        );
        assert_eq!(proxy_name(""), "hs_egress");
        assert_eq!(crate::key::key_proxy_name(""), "hs_key");
        assert_eq!(crate::mcpproxy::mcp_proxy_name(""), "hs_mcp");
        assert_eq!(container_listing_prefix(""), "s_");
        assert_eq!(network_listing_prefix(""), "agents_");

        assert_eq!(
            container_name("smoke_", "0123456789abcdef"),
            "smoke_s_0123456789abcdef".to_string()
        );
        assert_eq!(
            network_name("smoke_", "0123456789abcdef"),
            "smoke_agents_0123456789abcdef".to_string()
        );
        assert_eq!(proxy_name("smoke_"), "smoke_hs_egress");
        assert_eq!(crate::key::key_proxy_name("smoke_"), "smoke_hs_key");
        assert_eq!(crate::mcpproxy::mcp_proxy_name("smoke_"), "smoke_hs_mcp");
        assert_eq!(container_listing_prefix("smoke_"), "smoke_s_");
        assert_eq!(network_listing_prefix("smoke_"), "smoke_agents_");
    }

    /// The whole smoke config's effect on names, through the settings the backend is built from: the session's
    /// container, its network, and **all three** proxies — the ones an unprefixed smoke boot would replace on the machine.
    #[test]
    fn a_smoke_config_names_the_container_the_network_and_all_three_proxies() {
        let config = Config {
            container_prefix: "smoke_".to_string(),
            network_prefix: "smoke_".to_string(),
            ..Config::default()
        };
        let settings = ContainerSettings::of(&config);
        let container = SessionContainer::of(&settings, &session("holosmith", "0123456789abcdef"))
            .expect("a project with no recipe runs the base image");
        assert_eq!(container.name, "smoke_s_0123456789abcdef".to_string());
        assert_eq!(
            container.network,
            "smoke_agents_0123456789abcdef".to_string()
        );
        let run = container.run_args(false);
        assert!(
            run.windows(2)
                .any(|pair| pair == ["--name", "smoke_s_0123456789abcdef"]),
            "the run vector does not name the prefixed container: {run:?}"
        );
        assert!(
            run.windows(2)
                .any(|pair| pair == ["--network", "smoke_agents_0123456789abcdef"]),
            "the run vector does not join the prefixed network: {run:?}"
        );
        let egress = EgressProxy::of(&config);
        assert_eq!(egress.name, "smoke_hs_egress");
        assert!(
            egress
                .run_args()
                .iter()
                .any(|word| word == "smoke_hs_egress")
        );
        let key = KeyProxy::of(&config);
        assert_eq!(key.name, "smoke_hs_key");
        assert!(key.run_args().iter().any(|word| word == "smoke_hs_key"));
        let mcp = McpProxy::of(&config);
        assert_eq!(mcp.name, "smoke_hs_mcp");
        assert!(mcp.run_args().iter().any(|word| word == "smoke_hs_mcp"));
    }

    /// The six mounts: spec item 1's four, the agent's own directory (spec item 2), then the helper's binary.
    #[test]
    fn the_four_git_mounts_the_agent_directory_and_the_helper_are_the_six() {
        let mounts = container().mounts;
        let rendered: Vec<String> = mounts.all().iter().map(|mount| mount.argument()).collect();
        assert_eq!(
            rendered[..5],
            [
                "/srv/holosmith/projects/.worktrees/0123456789abcdef:/work",
                "/srv/holosmith/projects/holosmith/.git:/srv/holosmith/projects/holosmith/.git",
                "/srv/holosmith/projects/holosmith/.git/hooks:\
                 /srv/holosmith/projects/holosmith/.git/hooks:ro",
                "/srv/holosmith/projects/holosmith/.git/config:\
                 /srv/holosmith/projects/holosmith/.git/config:ro",
                "/var/lib/holosmith/sessions/0123456789abcdef/pi-home:\
                 /var/lib/holosmith/sessions/0123456789abcdef/pi-home",
            ]
        );
        // The sixth is the running binary at its own path, and the path is this process's rather than a value the
        // settings carry: a container mounts the release's own file, so the helper and the server are one artifact.
        let helper = crate::pty::binary_path();
        assert_eq!(mounts.helper.host, helper);
        assert_eq!(
            rendered[5],
            format!("{}:{}:ro", helper.display(), helper.display()),
            "the helper is mounted read-only at its own host path"
        );
    }

    /// D2 (spec item 14): two sessions of one project share no host path except the project's own
    /// `.git` tree, so neither can see the other's build and package caches.
    ///
    /// The caches D2 names are *inside* the paths a session mounts and nowhere else: `target/` and
    /// `node_modules/` are directories under the worktree, which is `/work` in the container, and pi's own cache
    /// is under its `pi-home`. So "no cache directory is shared between sessions" is exactly "the worktree and
    /// the agent directory are per session, and the only shared path is the repository's" — and this reads it
    /// out of the two **`docker run` vectors**, not out of a daemon, so a `-v` added anywhere the vector is built
    /// is visible to it rather than to a reviewer's eye.
    ///
    /// The shared paths are deliberate and are spec item 1's: a project's `.git` holds the object store, the refs
    /// and `worktrees/<id>`, so two sessions of one project see one repository — that is the design, not a cache,
    /// and git's own store there (`objects/`) is safe to share by being immutable. Its `hooks` and `config` are
    /// shared **read-only**, which is what item 1's hardening says. The helper's binary is the other shared path,
    /// and it is the machine's rather than a session's: one file, read-only, the same for every project. A second
    /// project shares nothing else at all, which the last assertion shows.
    #[test]
    fn two_sessions_share_nothing_but_the_projects_git_tree() {
        /// Every `-v host:at[:ro]` of a `docker run` vector, as `(host, read_only)`, in the vector's order.
        fn volumes(container: &SessionContainer) -> Vec<(PathBuf, bool)> {
            let arguments = container.run_args(false);
            let mut volumes = Vec::new();
            let mut rest = arguments.iter();
            while let Some(argument) = rest.next() {
                if argument != "-v" {
                    continue;
                }
                let Some(spec) = rest.next() else { break };
                // The three paths this build mounts are absolute and colon-free, so the short form splits on `:`
                // into host, destination and an optional `ro`. `Mount::argument` is the one producer of it.
                let mut fields = spec.split(':');
                let host = fields.next().expect("a -v names a host path");
                let _at = fields.next().expect("a -v names a destination");
                let read_only = fields.next() == Some("ro");
                volumes.push((PathBuf::from(host), read_only));
            }
            volumes
        }

        let one = SessionContainer::of(&settings(), &session("holosmith", "0123456789abcdef"))
            .expect("a project with no recipe runs the base image");
        let other = SessionContainer::of(&settings(), &session("holosmith", "fedcba9876543210"))
            .expect("a project with no recipe runs the base image");
        let theirs = volumes(&other);
        let shared: Vec<PathBuf> = volumes(&one)
            .into_iter()
            .map(|(host, _)| host)
            .filter(|host| theirs.iter().any(|(theirs, _)| theirs == host))
            .collect();

        // The whole sharing, exactly: the repository's `.git` directory, the two read-only paths under it, and the
        // helper's binary — one file per machine, which every session of every project mounts read-only.
        let git = one.mounts.git_dir.host.clone();
        assert_eq!(
            shared,
            vec![
                git.clone(),
                git.join("hooks"),
                git.join("config"),
                one.mounts.helper.host.clone(),
            ],
            "the two vectors share more than the project's .git tree and the machine's own binary"
        );
        // …of which only `.git` itself is writable, which is item 1's "objects, refs, logs and worktrees/<id>".
        for (host, read_only) in volumes(&one) {
            if host != git {
                continue;
            }
            assert!(!read_only, "the object store must be writable");
        }

        // The two per-session paths really are per session, and neither is inside the other: a worktree named
        // by the other session's id would be a session's files in another's container.
        assert_ne!(one.mounts.worktree.host, other.mounts.worktree.host);
        assert_ne!(one.mounts.agent.host, other.mounts.agent.host);
        for (left, right) in [
            (&one.mounts.worktree.host, &other.mounts.worktree.host),
            (&one.mounts.worktree.host, &other.mounts.agent.host),
            (&one.mounts.agent.host, &other.mounts.worktree.host),
            (&one.mounts.agent.host, &other.mounts.agent.host),
        ] {
            assert!(
                !right.starts_with(left),
                "{} holds {}'s files",
                left.display(),
                right.display()
            );
        }

        // And the one shared tree is the *project's*: a session of another project shares nothing at all, which
        // is what makes the claim about the path rather than about the naming of ids. (Two sessions never share
        // an id — it is the row's primary key — so the worktree's `.worktrees/<id>` needs no project in its
        // name.)
        let elsewhere = SessionContainer::of(&settings(), &session("other", "fedcba9876543210"))
            .expect("a project with no recipe runs the base image");
        let elsewhere_volumes = volumes(&elsewhere);
        for (host, _) in volumes(&one) {
            if host == one.mounts.helper.host {
                // The machine's own binary, not a session's: every project's container runs the same helper.
                continue;
            }
            assert!(
                !elsewhere_volumes.iter().any(|(theirs, _)| theirs == &host),
                "{} is shared across projects",
                host.display()
            );
        }
    }

    #[test]
    fn every_mount_but_the_worktree_keeps_its_host_path_inside_the_container() {
        // The worktree's `.git` file holds an absolute `gitdir:` under the project's repository, so a
        // different container path would point git at something that is not mounted (the module doc).
        let mounts = container().mounts;
        assert_ne!(
            mounts.worktree.host, mounts.worktree.at,
            "/work is the exception"
        );
        for mount in [
            &mounts.git_dir,
            &mounts.hooks,
            &mounts.config,
            &mounts.helper,
        ] {
            assert_eq!(
                mount.host,
                mount.at,
                "{} moved inside the container",
                mount.host.display()
            );
        }
        assert_eq!(mounts.worktree.at, Path::new(WORKDIR));
    }

    #[test]
    fn exactly_the_hooks_and_the_config_are_read_only() {
        let mounts = container().mounts;
        assert!(!mounts.worktree.read_only);
        assert!(
            !mounts.git_dir.read_only,
            "objects, refs, logs and worktrees/<id> are writable, so `.git` itself must be"
        );
        assert!(
            mounts.hooks.read_only,
            "a hook is a program the host would run"
        );
        assert!(
            mounts.config.read_only,
            "core.fsmonitor and core.sshCommand live here"
        );
        assert!(
            mounts.helper.read_only,
            "nothing in a session may write the server's own program"
        );
    }

    #[test]
    fn the_config_and_the_helper_are_files_and_the_other_four_are_directories() {
        // A kind the mount does not expect is a `-v` of the wrong thing: Docker would mount a directory
        // where git expects its config file, or the reverse.
        let mounts = container().mounts;
        assert_eq!(mounts.config.source, Source::File);
        assert_eq!(mounts.helper.source, Source::File);
        for mount in [
            &mounts.worktree,
            &mounts.git_dir,
            &mounts.hooks,
            &mounts.agent,
        ] {
            assert_eq!(mount.source, Source::Directory);
        }
    }

    /// The four blocks a session's container and one `image run` share, pinned as literals.
    ///
    /// One expectation per block, so a flag added, moved or re-valued in the shape is one edit here rather than a
    /// reviewer's memory of what the other caller spells. The test below is what makes the two callers read this
    /// value instead of their own copy of it.
    #[test]
    fn the_shared_shape_is_one_spelling_of_the_lifecycle_the_hardening_the_limits_and_the_identity()
    {
        let shape = SessionShape {
            limits: Limits {
                cpus: 3,
                memory_mb: 1024,
                pids: 64,
            },
            user: Some((1000, 1000)),
        };
        assert_eq!(shape.lifecycle(), vec!["-i", "--rm", "--init"]);
        assert_eq!(
            shape.hardening(),
            vec![
                "--cap-drop",
                "ALL",
                "--security-opt",
                "no-new-privileges",
                "--workdir",
                WORKDIR,
            ]
        );
        assert_eq!(
            shape.limit_flags(),
            vec!["--cpus", "3", "--memory", "1024m", "--pids-limit", "64"]
        );
        assert_eq!(shape.identity(), vec!["--user", "1000:1000"]);
        // With no tree to read there is no user, and nothing is named: the image's own user runs it.
        let unread = SessionShape {
            limits: Limits::default(),
            user: None,
        };
        assert_eq!(unread.identity(), Vec::<String>::new());
        // `arguments` is the four blocks in the order a caller passes them when it has no flags of its own between
        // them, which is `image run`'s order.
        let mut whole = shape.lifecycle();
        whole.extend(shape.hardening());
        whole.extend(shape.limit_flags());
        whole.extend(shape.identity());
        assert_eq!(shape.arguments(), whole);
    }

    /// The session's vector and a project's run take every shared flag from the one value (ADR-0130).
    ///
    /// Each block is asserted **whole and adjacent** in both vectors: a caller that spells a shared flag itself —
    /// with another order, another value, or not at all — loses the block and fails here. **And exactly once**: a
    /// caller that kept the block *and* pushed a second one of its own would pass that first assertion while being
    /// precisely the second spelling this value exists to prevent. The second half is what the run adds and the
    /// session alone has, so the split the ticket promises is a fact of the two vectors rather than of the shape's
    /// comments.
    #[test]
    fn the_session_and_a_project_run_take_their_shared_flags_from_one_value() {
        let shape = SessionShape {
            limits: Limits {
                cpus: 3,
                memory_mb: 1024,
                pids: 64,
            },
            user: Some((1000, 1000)),
        };
        let mut one = container();
        one.shape = shape;
        let session = one.run_args(false);
        let run = ImageRun {
            image: "hs-holosmith:0123456789abcdef".to_string(),
            work: PathBuf::from("/srv/holosmith/projects/holosmith"),
            command: vec!["npm".to_string(), "ci".to_string()],
            shape,
        };
        let arguments = run.run_args();

        for block in [
            shape.lifecycle(),
            shape.hardening(),
            shape.limit_flags(),
            shape.identity(),
        ] {
            for (who, vector) in [("the session", &session), ("the run", &arguments)] {
                assert!(
                    vector
                        .windows(block.len())
                        .any(|window| window == block.as_slice()),
                    "{who} does not carry {block:?} whole: {vector:?}"
                );
            }
        }
        for flag in [
            "--cap-drop",
            "--security-opt",
            "--workdir",
            "--cpus",
            "--memory",
            "--pids-limit",
            "--user",
        ] {
            for (who, vector) in [("the session", &session), ("the run", &arguments)] {
                let spelled = vector.iter().filter(|word| word.as_str() == flag).count();
                assert_eq!(
                    spelled, 1,
                    "{who} spells {flag} {spelled} times: {vector:?}"
                );
            }
        }

        let mut expected = vec!["run".to_string()];
        expected.extend(shape.arguments());
        expected.extend([
            "--network".to_string(),
            "none".to_string(),
            "-v".to_string(),
            "/srv/holosmith/projects/holosmith:/work".to_string(),
            "hs-holosmith:0123456789abcdef".to_string(),
            "npm".to_string(),
            "ci".to_string(),
        ]);
        assert_eq!(
            arguments, expected,
            "the run is the shared shape, `--network none`, one mount, the image and the command"
        );
        // The session's own half stayed with the session: no name, no environment, no session network.
        for absent in ["--name", "--env", "--detach"] {
            assert!(
                !arguments.contains(&absent.to_string()),
                "the run carries the session's {absent}: {arguments:?}"
            );
        }
    }

    #[test]
    fn the_run_arguments_pin_the_name_the_hardening_and_the_session_id() {
        let container = container();
        let arguments = container.run_args(false);
        assert_eq!(arguments[0], "run");
        for (flag, value) in [
            ("--name", "s_0123456789abcdef"),
            ("--cap-drop", "ALL"),
            ("--security-opt", "no-new-privileges"),
            ("--workdir", WORKDIR),
            ("--env", "HS_SESSION_ID=0123456789abcdef"),
        ] {
            let at = arguments
                .iter()
                .position(|argument| argument == flag)
                .unwrap_or_else(|| panic!("{flag} is missing from {arguments:?}"));
            assert_eq!(arguments[at + 1], value, "{flag}");
        }
        // The identity is the data root's owner when the tree can be read (ADR-0087), and the image's own user
        // otherwise. This fixture's data root may or may not exist on the machine running the tests, so the
        // assertion is the read's shape rather than a constant: a named uid is the owner, and nothing is named when
        // nothing could be read. The test below is the arm that proves the read itself.
        match container.shape.user {
            Some((uid, gid)) => assert!(
                arguments
                    .windows(2)
                    .any(|pair| pair[0] == "--user" && pair[1] == format!("{uid}:{gid}")),
                "the container read an owner and did not name it: {arguments:?}"
            ),
            None => assert!(
                !arguments.iter().any(|argument| argument == "--user"),
                "a container with no tree to read named a uid: {arguments:?}"
            ),
        }
    }

    #[test]
    fn the_session_container_runs_as_the_data_roots_owner() {
        // ADR-0087: the uid is read from the tree that must be writable, not assumed from the image's base.
        let dir =
            std::env::temp_dir().join(format!("holosmith-session-owner-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the data root is creatable");
        let mut settings = ContainerSettings::at("/projects", &dir);
        settings.image = "agent-image:0.1.0".to_string();
        let container = SessionContainer::of(&settings, &session("holosmith", "0123456789abcdef"))
            .expect("a project with no recipe runs the base image");
        let owner = owner_of(&dir).expect("the data root this test just made has an owner");
        assert_eq!(container.shape.user, Some(owner));
        let arguments = container.run_args(false);
        let at = arguments
            .iter()
            .position(|argument| argument == "--user")
            .unwrap_or_else(|| panic!("the container names no user: {arguments:?}"));
        assert_eq!(
            arguments[at + 1],
            format!("{}:{}", owner.0, owner.1),
            "the container does not run as the data root's owner"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A project's own recipe is the tag its container runs, the base image is the fallback, and a recipe that
    /// cannot become an image is the refusal the create answers — the one builder reads the one resolver
    /// ([`crate::projectimage::resolve`], ADR-0123).
    #[test]
    fn a_projects_recipe_names_the_image_its_container_runs() {
        let dir =
            std::env::temp_dir().join(format!("holosmith-session-image-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let projects = dir.join("projects");
        std::fs::create_dir_all(projects.join("plain")).expect("the project is creatable");
        std::fs::create_dir_all(projects.join("built").join("docker"))
            .expect("the recipe's directory is creatable");
        let recipe = projects
            .join("built")
            .join(crate::projectimage::DEFAULT_RECIPE);
        std::fs::write(&recipe, b"FROM holosmith-base:0.1.0\n").expect("the recipe is writable");
        let mut settings = ContainerSettings::at(&projects, dir.join("data"));
        settings.image = "holosmith-base:0.1.0".to_string();

        let plain = SessionContainer::of(&settings, &session("plain", "0123456789abcdef"))
            .expect("a project with no recipe runs the base image");
        assert_eq!(plain.image, "holosmith-base:0.1.0");
        let built = SessionContainer::of(&settings, &session("built", "0123456789abcdef"))
            .expect("a written recipe is an image");
        assert!(built.image.starts_with("hs-built:"), "{}", built.image);
        assert_ne!(built.image, plain.image);
        // The image is the first non-flag argument, so the run vector carries it and the command follows.
        let arguments = built.run_args(false);
        let at = arguments
            .iter()
            .position(|argument| *argument == built.image)
            .unwrap_or_else(|| panic!("the run vector does not carry the image: {arguments:?}"));
        // The image is followed by the helper at its own path, so the command is the same value's for every session.
        assert_eq!(
            arguments[at + 1],
            built.mounts.helper.at.display().to_string()
        );

        // A recipe Docker would refuse is the refusal, with the sentence that names the path.
        std::fs::write(&recipe, b"  \n").expect("the recipe is writable");
        let refused = SessionContainer::of(&settings, &session("built", "0123456789abcdef"))
            .expect_err("an empty recipe is not an image");
        assert!(
            refused.sentence().contains(&recipe.display().to_string()),
            "the refusal does not name the recipe: {}",
            refused.sentence()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The whole command is one value's, and the container's main process is the helper with pi after it.
    ///
    /// `-i` without `--detach` is what keeps the server holding this process's stdio and its exit code, and `-t` is
    /// absent on purpose: Docker refuses to attach a terminal to a caller without one, and the terminal is the
    /// helper's, inside the container (ADR-0135 D4, ADR-0136). The words after the image are `crate::agent::command`'s
    /// and nothing here spells them a second time — including the delegation extension's two, which is why this asks
    /// for the image that carries it: the shape without them is `agent`'s own test.
    #[test]
    fn the_container_is_attached_and_its_main_process_is_the_helper_running_pi() {
        let container = container();
        let arguments = container.run_args(true);
        assert!(
            arguments.contains(&"-i".to_string()),
            "the helper's stdin and stdout are this process's: {arguments:?}"
        );
        for absent in ["--detach", "-t"] {
            assert!(
                !arguments.contains(&absent.to_string()),
                "a container started with {absent} is not the shape a session runs in: {arguments:?}"
            );
        }
        let image = arguments
            .iter()
            .position(|argument| argument == "agent-image:0.1.0")
            .expect("the image is in the run vector");
        let launched: Vec<&str> = arguments[image + 1..].iter().map(String::as_str).collect();
        let helper = container.mounts.helper.at.display().to_string();
        assert_eq!(
            launched,
            [
                helper.as_str(),
                "pty",
                "--protocol",
                "1",
                "--",
                "pi",
                "--approve",
                "--continue",
                "-e",
                crate::agent::SUBAGENTS,
                "--model",
                "claude-sonnet-4.5",
                "--thinking",
                "high",
            ],
            "the helper at the path its mount binds, then pi with the row's own model and thinking level"
        );
        // The helper the container runs is the file the sixth mount binds, read-only: a path spelled here and not
        // derived from the mount would be a command that runs nothing.
        assert_eq!(container.mounts.helper.host, container.mounts.helper.at);
        assert!(container.mounts.helper.read_only);
    }

    /// The launch variables of spec item 2 — the agent's directory and the four switches — the commit author's
    /// file beside them, and the terminal's type. The commit author's is ADR-0103's, and it is a path like the
    /// first: a session's `git commit` has no author without it. `TERM` is the pty's, and it is the one value here
    /// that is about how the screen is drawn rather than about what the program may do.
    #[test]
    fn the_launch_environment_is_the_agent_directory_the_gitconfig_and_the_switches() {
        let container = container();
        let arguments = container.run_args(false);
        let mut environment: Vec<String> = Vec::new();
        for (index, argument) in arguments.iter().enumerate() {
            if argument == "--env" {
                environment.push(arguments[index + 1].clone());
            }
        }
        assert_eq!(
            environment,
            [
                "HS_SESSION_ID=0123456789abcdef".to_string(),
                "PI_CODING_AGENT_DIR=/var/lib/holosmith/sessions/0123456789abcdef/pi-home"
                    .to_string(),
                // The terminal's type: a container started without a local terminal has none, and pi's screen is a
                // full-screen program.
                "TERM=xterm-256color".to_string(),
                "GIT_CONFIG_GLOBAL=/var/lib/holosmith/sessions/0123456789abcdef/pi-home/gitconfig"
                    .to_string(),
                "NO_PROXY=key-proxy,mcp-proxy".to_string(),
                "PI_OFFLINE=1".to_string(),
                "PI_SKIP_VERSION_CHECK=1".to_string(),
                "PI_TELEMETRY=0".to_string(),
                // The only route out, with this session's id as the proxy's username (item 2).
                "HTTPS_PROXY=http://0123456789abcdef@egress-proxy:3128".to_string(),
            ]
        );
    }

    #[test]
    fn the_proxy_url_is_the_sessions_id_as_the_username_and_no_secret() {
        // The acceptance's two bullets reconcile here: the proxy's address is `egress-proxy:3128`, and the
        // *username* is the session id — which is what `Proxy-Authorization` carries and what the proxy's log
        // line attributes a request to. The password is empty on purpose: nothing checks it, and a secret in an
        // environment variable is what item 2 forbids.
        assert_eq!(
            proxy_url("0123456789abcdef"),
            "http://0123456789abcdef@egress-proxy:3128"
        );
        assert_eq!(PROXY_ALIAS, "egress-proxy");
        assert_eq!(crate::egress::PORT, 3128);
        assert!(
            !proxy_url("x").trim_start_matches("http://").contains(":@"),
            "an empty password would be a colon; there is no password at all"
        );
    }

    #[test]
    fn the_proxy_container_is_detached_restarting_and_lives_on_the_egress_network() {
        let proxy = EgressProxy {
            image: crate::images::proxy_image(),
            name: crate::container::PROXY_NAME.to_string(),
            allow: vec!["crates.io".to_string(), "static.crates.io".to_string()],
        };
        let arguments = proxy.run_args();
        assert_eq!(arguments[0], "run");
        assert!(
            arguments.contains(&"--detach".to_string()),
            "nothing reads the proxy's stdio: {arguments:?}"
        );
        assert!(
            !arguments.contains(&"--rm".to_string()),
            "`--rm` and `--restart` conflict, so a restart policy rules it out: {arguments:?}"
        );
        let flag = |name: &str| -> String {
            arguments[arguments.iter().position(|a| a == name).expect(name) + 1].clone()
        };
        assert_eq!(flag("--name"), PROXY_NAME);
        assert_eq!(flag("--network"), crate::docker::EGRESS_NETWORK);
        assert_eq!(
            flag("--restart"),
            "unless-stopped",
            "spec item 10's deploy step"
        );
        assert_eq!(flag("--cap-drop"), "ALL");
        assert_eq!(flag("--security-opt"), "no-new-privileges");
        // The image is the one step 3 builds, and nothing of the host's is mounted into it: the binary the
        // container runs is the copy the image was built with, so a running proxy cannot be a different build
        // than the server that started it (ADR-0045, ADR-0057).
        assert!(
            arguments
                .iter()
                .any(|argument| *argument == crate::images::proxy_image()),
            "the run vector does not name the proxy image: {arguments:?}"
        );
        assert!(
            !arguments.iter().any(|argument| argument.contains(":ro")),
            "the proxy binds something of the host's read-only: {arguments:?}"
        );
        assert_eq!(flag("--entrypoint"), crate::images::BINARY_IN_IMAGE);
        // The command is the proxy's own subcommand, with the allow-list as arguments rather than as a mount
        // the container would have to read.
        let image = arguments
            .iter()
            .position(|argument| *argument == crate::images::proxy_image())
            .expect("the image is in the run vector");
        assert_eq!(
            &arguments[image + 1..],
            [
                "proxy",
                "egress",
                "--listen",
                "0.0.0.0:3128",
                "--allow",
                "crates.io",
                "--allow",
                "static.crates.io",
            ]
        );
        // No mount at all: not the data root, not the projects root, not the daemon's socket, and not this
        // binary — the image carries it. The proxy reads nothing and writes nothing, so there is nothing for it
        // to reach.
        assert_eq!(
            arguments
                .iter()
                .filter(|argument| *argument == "-v")
                .count(),
            0,
            "{arguments:?}"
        );
    }

    #[test]
    fn the_key_proxy_mounts_only_the_directory_the_key_file_lives_in() {
        let proxy = KeyProxy {
            image: crate::images::proxy_image(),
            name: crate::key::KEY_PROXY_NAME.to_string(),
            keys: PathBuf::from("/var/lib/holosmith/secrets/keys.toml"),
        };
        let arguments = proxy.run_args();
        let flag = |name: &str| -> String {
            arguments[arguments.iter().position(|a| a == name).expect(name) + 1].clone()
        };
        assert_eq!(arguments[0], "run");
        assert!(arguments.contains(&"--detach".to_string()));
        assert_eq!(flag("--name"), crate::key::KEY_PROXY_NAME);
        assert_eq!(flag("--network"), crate::docker::EGRESS_NETWORK);
        assert_eq!(flag("--network-alias"), crate::key::KEY_PROXY_ALIAS);
        assert_eq!(flag("--restart"), "unless-stopped");
        assert_eq!(flag("--cap-drop"), "ALL");
        assert_eq!(flag("--security-opt"), "no-new-privileges");
        assert_eq!(
            flag("-v"),
            "/var/lib/holosmith/secrets:/var/lib/holosmith/secrets:ro"
        );
        // Very deliberately one: the directory the key file lives in, and nothing else. The binary is inside the
        // image (ADR-0057), and a data root or a project would be a mount this container has no business having.
        let mounted: Vec<&String> = arguments
            .windows(2)
            .filter(|pair| pair[0] == "-v")
            .map(|pair| &pair[1])
            .collect();
        assert_eq!(
            mounted,
            ["/var/lib/holosmith/secrets:/var/lib/holosmith/secrets:ro"],
            "{arguments:?}"
        );
        assert!(
            arguments
                .iter()
                .any(|argument| argument
                    == "/var/lib/holosmith/secrets:/var/lib/holosmith/secrets:ro"),
            "the directory the key file lives in is mounted read-only at its own path: {arguments:?}"
        );
        // The file itself must not be a mount source: `Store` writes it by rename, and a file bind mount pins
        // the inode, so the proxy would keep reading the store as it was when the container started — every
        // session's dummy would be unknown.
        assert!(
            !arguments.iter().any(|argument| argument
                == "/var/lib/holosmith/secrets/keys.toml:/var/lib/holosmith/secrets/keys.toml:ro"),
            "the key file is mounted as a file, which a rename cannot reach: {arguments:?}"
        );
        assert_eq!(
            flag("--keys"),
            "/var/lib/holosmith/secrets/keys.toml",
            "the proxy still names the file inside the mounted directory"
        );
        let image = arguments
            .iter()
            .position(|argument| *argument == crate::images::proxy_image())
            .expect("the image is in the run vector");
        assert_eq!(
            &arguments[image + 1..],
            [
                "proxy",
                "key",
                "--listen",
                "0.0.0.0:8080",
                "--keys",
                "/var/lib/holosmith/secrets/keys.toml",
            ]
        );
    }

    #[test]
    fn the_mcp_proxy_is_the_key_proxy_s_shape_under_its_own_name_and_alias() {
        // The third container's whole difference from `hs_key` is which name and alias it takes and which subcommand
        // it runs: the store is mounted the same way, and the hardening is the same hardening. A session reaches it only
        // while `[linear] mcp` configures one, and that difference is `DockerBackend`'s join (`apply_mcp_proxy`), not a
        // flag here.
        let proxy = McpProxy {
            image: crate::images::proxy_image(),
            name: crate::mcpproxy::MCP_PROXY_NAME.to_string(),
            keys: PathBuf::from("/var/lib/holosmith/secrets/keys.toml"),
        };
        let arguments = proxy.run_args();
        let flag = |name: &str| -> String {
            arguments[arguments.iter().position(|a| a == name).expect(name) + 1].clone()
        };
        assert_eq!(arguments[0], "run");
        assert_eq!(flag("--name"), crate::mcpproxy::MCP_PROXY_NAME);
        assert_eq!(flag("--network"), crate::docker::EGRESS_NETWORK);
        assert_eq!(flag("--network-alias"), crate::mcpproxy::MCP_PROXY_ALIAS);
        assert_eq!(flag("--restart"), "unless-stopped");
        assert_eq!(flag("--cap-drop"), "ALL");
        assert_eq!(flag("--security-opt"), "no-new-privileges");
        assert_eq!(
            flag("-v"),
            "/var/lib/holosmith/secrets:/var/lib/holosmith/secrets:ro",
            "the store is mounted as its directory, for the key proxy's rename reason"
        );
        assert_eq!(
            proxy.mount(),
            PathBuf::from("/var/lib/holosmith/secrets"),
            "the store is mounted by its directory, the key proxy's rule"
        );
        let image = arguments
            .iter()
            .position(|argument| *argument == crate::images::proxy_image())
            .expect("the image is in the run vector");
        assert_eq!(
            &arguments[image + 1..],
            [
                "proxy",
                "mcp",
                "--listen",
                "0.0.0.0:8090",
                "--keys",
                "/var/lib/holosmith/secrets/keys.toml",
            ]
        );
    }

    #[test]
    fn the_key_proxy_runs_as_the_key_stores_owner() {
        // The store is a 0700 directory and a 0600 file belonging to the user `serve` runs as, and the container
        // is `--cap-drop ALL`, which takes root's `DAC_OVERRIDE` with it. A container running as uid 0 therefore
        // cannot read the machine's own key file: it fails to prepare a store it can see, exits 1, and
        // `--restart unless-stopped` loops it — measured at the first gate run, where the old proxy image
        // only worked because its base's user happened to be uid 1000. Taking the owner from the file makes the
        // identity explicit, and this is the test that keeps it from decaying back into "whatever the base says".
        use std::os::unix::fs::MetadataExt as _;
        let dir = std::env::temp_dir().join(format!("holosmith-key-owner-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a temp directory");
        let keys = dir.join("keys.toml");
        std::fs::write(&keys, "").expect("a key file the proxy may be told about");
        let metadata = std::fs::metadata(&keys).expect("the file this test just wrote");
        let proxy = KeyProxy {
            image: crate::images::proxy_image(),
            name: crate::key::KEY_PROXY_NAME.to_string(),
            keys: keys.clone(),
        };
        let arguments = proxy.run_args();
        let position = arguments
            .iter()
            .position(|argument| argument == "--user")
            .unwrap_or_else(|| panic!("the key proxy runs as nobody in particular: {arguments:?}"));
        assert_eq!(
            arguments[position + 1],
            format!("{}:{}", metadata.uid(), metadata.gid()),
            "the container's user is not the key store's owner: {arguments:?}"
        );
        assert_eq!(
            metadata.uid(),
            std::fs::metadata(std::env::current_exe().expect("this test's own path"))
                .expect("the test binary")
                .uid(),
            "this machine's test binary is not owned by the user running it, so the assertion above proves \
             nothing about the real case"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_proxy_takes_the_machines_image_and_allow_list() {
        // Built from the config rather than from `ContainerSettings`: the proxy has no session, so it has no
        // mounts and no limits, and the image it runs is named from this binary's own version (ADR-0045).
        let config = Config {
            base_image: "holosmith-base:0.1.0".to_string(),
            egress: crate::config::Egress {
                allow: vec!["crates.io".to_string()],
            },
            ..Config::default()
        };
        let proxy = EgressProxy::of(&config);
        assert_eq!(
            proxy.image,
            format!("holosmith-proxy:{}", crate::VERSION),
            "the proxy image is this binary's own version, not the configured session image"
        );
        assert_eq!(proxy.allow, ["crates.io"]);
    }

    #[test]
    fn a_mount_whose_source_is_not_on_disk_is_reported_rather_than_created() {
        // `docker run -v` creates a missing source as a root-owned empty directory, so a projects root
        // that is not there would give the agent an empty `/work` and no error at all.
        let binary = std::env::current_exe().expect("this test's own path");
        let mounts = Mounts::of(
            &Worktree::of(
                Path::new("/nonexistent/projects"),
                "holosmith",
                "0123456789abcdef",
            ),
            PathBuf::from("/nonexistent/data/sessions/0123456789abcdef/pi-home"),
            &binary,
        );
        let error = mounts
            .check()
            .expect_err("nothing is missing only if nothing exists");
        let sentence = error.to_string();
        assert!(
            sentence.starts_with("the worktree cannot be mounted: "),
            "{sentence}"
        );
        for path in [
            "/nonexistent/projects/.worktrees/0123456789abcdef",
            "/nonexistent/projects/holosmith/.git",
            "/nonexistent/projects/holosmith/.git/hooks",
            "/nonexistent/projects/holosmith/.git/config",
            "/nonexistent/data/sessions/0123456789abcdef/pi-home",
        ] {
            assert!(
                sentence.contains(&format!("{path} is not there")),
                "{path} is not named in {sentence}"
            );
        }
    }

    #[test]
    fn a_source_of_the_wrong_kind_is_named_as_the_wrong_kind() {
        // The failure this catches is a repository whose `.git` is a *file* (a submodule or a linked
        // worktree), which refuses at the create; the mount check is the second line of defence
        // and says which source it was rather than "not there".
        let dir = crate::container::tests::scratch("wrong-kind");
        let projects = dir.join("projects");
        let repository = projects.join("holosmith");
        std::fs::create_dir_all(repository.join(".git/hooks")).expect("writable");
        std::fs::write(repository.join(".git/config"), "").expect("writable");
        std::fs::create_dir_all(projects.join(".worktrees/0123456789abcdef")).expect("writable");
        // `.git` is right; the worktree directory is a file this time.
        std::fs::remove_dir_all(projects.join(".worktrees/0123456789abcdef")).expect("writable");
        std::fs::write(projects.join(".worktrees/0123456789abcdef"), "").expect("writable");
        std::fs::create_dir_all(dir.join("data/sessions/0123456789abcdef/pi-home"))
            .expect("writable");
        let binary = std::env::current_exe().expect("this test's own path");
        let mounts = Mounts::of(
            &Worktree::of(&projects, "holosmith", "0123456789abcdef"),
            dir.join("data/sessions/0123456789abcdef/pi-home"),
            &binary,
        );
        let error = mounts
            .check()
            .expect_err("a file where a directory belongs");
        let sentence = error.to_string();
        assert!(sentence.contains("is not a directory"), "{sentence}");
        assert!(!sentence.contains("is not a file"), "{sentence}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A helper path this process could not name is a source that is not there, so the mount check refuses the create
    /// rather than mounting a different program.
    ///
    /// [`crate::pty::binary_path`] answers the empty path when it cannot name this process's own file, and no disk holds
    /// the empty path. `/proc/self/exe` would not be a substitute: it exists on every Linux host, so this check would
    /// pass it and the daemon would resolve it in **its** namespace — `dockerd`'s executable, mounted read-only into the
    /// container in place of the server's.
    #[test]
    fn a_helper_path_this_process_could_not_name_is_refused_rather_than_mounted() {
        let dir = crate::container::tests::scratch("unnamed-helper");
        let projects = dir.join("projects");
        let repository = projects.join("holosmith");
        std::fs::create_dir_all(repository.join(".git/hooks")).expect("writable");
        std::fs::write(repository.join(".git/config"), "").expect("writable");
        std::fs::create_dir_all(projects.join(".worktrees/0123456789abcdef")).expect("writable");
        std::fs::create_dir_all(dir.join("data/sessions/0123456789abcdef/pi-home"))
            .expect("writable");
        let mounts = Mounts::of(
            &Worktree::of(&projects, "holosmith", "0123456789abcdef"),
            dir.join("data/sessions/0123456789abcdef/pi-home"),
            Path::new(""),
        );
        let error = mounts.check().expect_err("the empty path is on no disk");
        let sentence = error.to_string();
        // One problem, so every other source this session owns exists and the sentence is the helper's own.
        assert!(sentence.ends_with("is not there"), "{sentence}");
        assert!(
            !sentence.contains(';'),
            "more than the helper is missing: {sentence}"
        );
        assert!(!sentence.contains("/proc/self/exe"), "{sentence}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A scratch directory outside the repository, removed by the caller.
    fn scratch(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "holosmith-container-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the scratch directory is creatable");
        path
    }
}
