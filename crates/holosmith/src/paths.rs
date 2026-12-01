//! Where a machine's install tree is, for the commands that read it rather than write it.
//!
//! One directory holds a machine's state — the data root, the release tree, the projects — and the config file and the
//! user unit sit beside it, so a command that reads the tree has to resolve those paths the same way every time it
//! answers a question about them. [`Root`] is that resolution: `HOLOSMITH_ROOT` or [`crate::config::default_root`], and
//! `--config` or [`crate::config::config_path`], both made absolute.
//!
//! **Nothing here writes.** The machine's own writer is `scripts/deploy.sh` (a run's tree, release, unit and log are
//! its phases), which is why this module is the readers' — `doctor`, `uninstall`, the release tree the update route
//! names and the `version` a running process reports — and not a deploy pass in disguise.
//!
//! **The config file is deliberately not under the root.** It is the one file in an install a person edits, so it lives
//! at `--config`'s or `crate::config::config_path`'s `~/.config/holosmith.toml`, and `--root` moves the state and only
//! the state. The pair is one value because a unit names both and a reader of one usually needs the other.

use std::path::{Path, PathBuf};

use crate::config::{self, Config};

/// The unit file's name, which is also the argument `systemctl` gets.
pub const UNIT_NAME: &str = "holosmith.service";

/// The **user** manager's directory, inside the config's own: `<config dir>/systemd/user`.
///
/// It is the user manager's because the unit is the operator's own account (ADR-0088): a system unit would need root
/// to install, and a user unit that carries no mount or namespace directive is the one sandbox shape that does not
/// hand the daemon a `PrivateUsers=` mapping.
const USER_UNIT_DIR: &str = "systemd/user";

/// One path made absolute, or kept verbatim when the kernel cannot answer.
///
/// The commands that print a path back to an operator need it — `uninstall`'s resume line, a config's two roots — and a
/// path made absolute is one an operator can paste from another directory. One function, because a helper whose whole
/// job is "the same path" should not exist twice.
pub fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The install tree and the config file it belongs to: where a machine's state is, and which file describes it.
///
/// Every state path here is `<root>/…` whether the root is `~/.local/share/holosmith` or `target/case/tree`, so nothing
/// is prefixed and nothing is conditional. The config file is the one path that is not under the root (see this
/// module's header), which makes `--config` the one flag that moves the unit besides the config: a unit names the
/// config's path in its `ExecStart` and is installed by the run that wrote that file, so the two are one deliverable in
/// one tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    path: PathBuf,
    config: PathBuf,
}

impl Root {
    /// The root `--root` names, `HOLOSMITH_ROOT`, or the account's state directory; and the config file `--config`
    /// names or the account's own. Both are made absolute, so a path a command prints means the same tree from another
    /// directory.
    pub fn resolve(root: Option<PathBuf>, config: Option<PathBuf>) -> Self {
        Self {
            path: absolute(&root.unwrap_or_else(config::root)),
            config: config.map_or_else(config::config_path, |config| absolute(&config)),
        }
    }

    /// The root itself: the directory the data root, the release tree and the projects are under, owned by the account
    /// that runs the daemon.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The config file: `--config`'s path, or `~/.config/holosmith.toml`.
    pub fn config_file(&self) -> PathBuf {
        self.config.clone()
    }

    /// `/home/you/.config`: the directory the config file lives in — one of the two directories an install creates
    /// that are not under the root, the other being [`Self::unit`]'s.
    pub fn config_dir(&self) -> Option<PathBuf> {
        self.config.parent().map(Path::to_path_buf)
    }

    /// `<root>/data`: the data root's default.
    pub fn data_root(&self) -> PathBuf {
        self.path.join(config::DATA_DIR)
    }

    /// `<root>/projects`: the projects root's default.
    pub fn projects_root(&self) -> PathBuf {
        self.path.join(config::PROJECTS_DIR)
    }

    /// `<root>/releases`: the release tree [`crate::release::Release::at`] takes.
    pub fn releases(&self) -> PathBuf {
        self.path.join(crate::release::RELEASES)
    }

    /// `<root>/current`: the symlink systemd executes through.
    pub fn current(&self) -> PathBuf {
        self.path.join(crate::release::CURRENT)
    }

    /// `<config dir>/systemd/user/holosmith.service`: the unit, in the directory systemd's **user** manager reads.
    ///
    /// The directory is [`USER_UNIT_DIR`] beside [`Self::config_file`], so a machine whose config is
    /// `~/.config/holosmith.toml` gets `~/.config/systemd/user/holosmith.service` — the path a user unit is enabled
    /// from, derived from the account's own home rather than spelled.
    ///
    /// The consequence is worth naming: a config outside a systemd user-unit tree (`--config /etc/holosmith.toml`)
    /// puts the unit where no user manager loads it, and a deploy's `systemctl --user enable --now` then fails with
    /// `Unit … not found` after its report has said the service step changed.
    pub fn unit(&self) -> PathBuf {
        self.unit_dir().join(UNIT_NAME)
    }

    /// `<config dir>/systemd/user`: the directory [`Self::unit`] is in.
    fn unit_dir(&self) -> PathBuf {
        // This arm is the **empty** config path's: every other path has a parent, and a bare file name
        // (`--config holosmith.toml`) has `Some("")`, so that input keeps a relative unit path instead of reaching
        // here. Under `/` the write fails loudly, which is the shape a path that cannot be an install should have.
        self.config_dir()
            .unwrap_or_else(|| PathBuf::from("/"))
            .join(USER_UNIT_DIR)
    }

    /// The config an install writes: a clone whose two roots are the root's, so the rendered file names the machine it
    /// was installed on rather than the defaults it may have been read with.
    ///
    /// Only the two roots are moved. Everything else in a config is a fact about the host — the listen addresses, the
    /// docker socket, an image name — and rewriting those would describe a machine that does not exist.
    pub fn config(&self, config: &Config) -> Config {
        Config {
            data_root: self.data_root(),
            projects_root: self.projects_root(),
            ..config.clone()
        }
    }

    /// Where this tree is, as one phrase for a sentence an operator reads.
    pub fn describe(&self) -> String {
        self.path.display().to_string()
    }
}
