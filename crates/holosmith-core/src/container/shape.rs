//! The shared session shape: limits, identity and the flags a container carries because it is a session's.

use std::path::Path;

use super::WORKDIR;

/// How a session's outer container is launched for its runtime.
///
/// A standard runtime runs the helper as the host worktree uid directly. Sysbox starts its container as root inside
/// the session's user namespace so `session-init` can start the inner Docker daemon, then drops the pty/agent to the
/// same host worktree uid; the outer container therefore carries `--user 0:0` rather than the agent's identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionLaunch {
    Standard,
    Sysbox,
}

impl SessionLaunch {
    /// The launch shape for a resolved runtime: Sysbox is the one launch that starts `session-init` as root-in-userns.
    pub fn of(runtime: &crate::runtime::RuntimeRef) -> Self {
        if runtime.is_sysbox() {
            Self::Sysbox
        } else {
            Self::Standard
        }
    }
}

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

/// One path's owner, as `(uid, gid)`, or `None` when it cannot be read.
///
/// One function for the containers that name an identity — a session's, and both keyed proxies, which read it from the
/// key store's file — because "who owns the thing the container must write" is one question (ADR-0087).
pub fn owner_of(path: &Path) -> Option<(u32, u32)> {
    let metadata = std::fs::metadata(path).ok()?;
    use std::os::unix::fs::MetadataExt as _;
    Some((metadata.uid(), metadata.gid()))
}

/// The flags a container has because it is a session's: its lifecycle, its hardening, its limits and its identity.
///
/// Two callers pass them: `SessionContainer::run_args`, which interleaves its own name, network, environment and
/// mounts, and `ImageRun::run_args`, which passes the shared blocks in a row. The blocks are four rather than one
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
        self.hardening_at(WORKDIR)
    }

    /// The same hardening flags with an explicit container working directory.
    ///
    /// A Retrospective's one writable mount is `/out` and it has no worktree, so it shares the capability and
    /// privilege hardening while naming its own working directory.
    pub fn hardening_at(&self, workdir: &str) -> Vec<String> {
        [
            "--cap-drop",
            "ALL",
            "--security-opt",
            "no-new-privileges",
            "--workdir",
            workdir,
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

    /// The outer container's identity for `launch`.
    ///
    /// A standard session runs the helper as [`SessionShape::user`]. A Sysbox session starts root-in-userns so its
    /// `session-init` can own the inner dockerd, and drops to the same user before it execs the terminal helper; the
    /// target user is still [`SessionShape::user`], never lost.
    pub fn identity_for(&self, launch: SessionLaunch) -> Vec<String> {
        match launch {
            SessionLaunch::Standard => self.identity(),
            SessionLaunch::Sysbox => vec!["--user".to_string(), "0:0".to_string()],
        }
    }

    /// Every shared flag, in the order a caller passes them when it has no flags of its own between them.
    pub fn arguments(&self) -> Vec<String> {
        self.arguments_for(SessionLaunch::Standard)
    }

    /// Every shared flag for `launch`.
    pub fn arguments_for(&self, launch: SessionLaunch) -> Vec<String> {
        let mut arguments = self.lifecycle();
        arguments.extend(self.hardening());
        arguments.extend(self.limit_flags());
        arguments.extend(self.identity_for(launch));
        arguments
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sysbox_outer_container_runs_root_in_userns_while_keeping_the_agent_identity() {
        let shape = SessionShape {
            limits: Limits::default(),
            user: Some((1000, 1001)),
        };
        assert_eq!(
            shape.identity_for(SessionLaunch::Standard),
            ["--user", "1000:1001"]
        );
        assert_eq!(shape.identity_for(SessionLaunch::Sysbox), ["--user", "0:0"]);
        let sysbox = crate::runtime::RuntimeRef {
            logical: crate::runtime::RuntimeName::parse("sysbox").expect("valid runtime name"),
            host: crate::runtime::SYSBOX_RUNTIME.to_string(),
        };
        let standard = crate::runtime::RuntimeRef::default();
        assert_eq!(SessionLaunch::of(&sysbox), SessionLaunch::Sysbox);
        assert_eq!(SessionLaunch::of(&standard), SessionLaunch::Standard);
    }
}
