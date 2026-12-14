//! A project's own `holosmith.toml`: the one file in a project that names its image recipe.
//!
//! Every project carries one, committed with it. A project is a repository, and the file is the project's own
//! statement of which recipe its sessions' image is built from — `dockerfile`, a path relative to the project root.
//! It sits beside the recipe rather than on the machine, so an operator moves the recipe in one diff and an agent
//! reads the file in its own worktree.
//!
//! **It is not the machine's config** (`~/.config/holosmith.toml`, [`crate::config`]). That file holds
//! `projects_root` and the `base_image` a project's recipe extends, it is written by the deploy's tree phase and read
//! by the unit's `ExecStartPre`, and it belongs to the machine rather than to any repository. The two share a name
//! because both are one file a person edits, and they share nothing else (ADR-0189).
//!
//! Three rules, and each is what makes this a file rather than a config key:
//!
//! - **`name` is generated and never read.** The directory is authoritative: it is the tag `hs-<name>`, the branch a
//!   session's worktree hangs off, the container prefix and the backup bundle's name. A mismatch check would refuse a
//!   project over a fact nothing reads, so there is none.
//! - **`dockerfile` replaces [`crate::projectimage::DEFAULT_RECIPE`] and is confined to the tree**: relative, holding
//!   no `..`, not absolute. That is a trust boundary and not a style rule — the repository supplies this value, and a
//!   repository may not name a file outside itself. An absent file is the default recipe, and a named path that does
//!   not exist is the base image.
//! - **An unknown key is refused**, with [`crate::config::Problems`]' positions, so the sentence is
//!   `path:line:col: key: message` and the fix is one edit in one file.
//!
//! The file is read from the **host checkout** and never from a session's worktree, so an agent's edit takes effect
//! after the merge and in a new session — the rule the recipe already has (ADR-0123 D1).
//!
//! **This module is the file's identity and its two writers; [`crate::config::project`] is its reader.** The parse lives
//! in `config/` because that is the one module in this build that parses TOML, and its problems are that module's own
//! type — so [`read`] and [`ProjectFile`] are re-exported from there rather than written a second time here.
//!
//! Two operations put the file in place, and both commit it: [`install`] into a clone (`project add`), and [`create`]
//! into a directory that is not a repository yet (the app's New project). One spelling of the bytes, of the commit's
//! message and of the identity the commit carries.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::worktree::{self, GitError};

/// The reader and the value it answers, from the one module that parses TOML: [`crate::config::project`].
pub use crate::config::project::{ProjectFile, read};

/// The file's name inside a project root.
///
/// The same name as the machine's config file and a different file: this one is committed in a project's repository,
/// and [`crate::config::CONFIG_FILE`] is the machine's.
pub const FILE: &str = "holosmith.toml";

/// The message of the one commit either writer makes, so a project's history reads the same whichever made it.
pub const COMMIT_MESSAGE: &str = "Add holosmith.toml";

/// The file's own text, as both writers write it: the comment that says which file this is, the generated name and
/// the recipe's path.
///
/// `name` is a project name ([`crate::projects::name_is_valid`]: letters, digits, `.`, `_` and `-` alone), so it is
/// safe in a basic string with no escaping. The rendered text parses back to the value it was written from — the unit
/// tests hold those two together, which is what keeps a hand-written file and a generated one the same thing.
pub fn render(name: &str, dockerfile: &str) -> String {
    format!(
        "# {FILE} — this project's own file, committed with it.\n\
         # The machine's config is a different file: ~/.config/{FILE}.\n\
         name = \"{name}\"          # generated from the directory name; never read\n\
         dockerfile = \"{dockerfile}\"\n"
    )
}

/// What putting the file into a repository found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Installed {
    /// The file was not there: it was written and committed.
    Written,
    /// A file was already at that path, and it was left exactly as it was — including a link, and a link to nothing.
    Present,
}

/// Write the default file into `repository` and commit it, or leave the one it carries alone.
///
/// The file is written and committed together, so the project states its recipe in one commit — `project add`'s clone
/// is one commit ahead of its origin because of it, which the command's docs say.
///
/// **Hooks never run and the commit is never signed**: `-c core.hooksPath=/dev/null` and
/// `-c commit.gpgsign=false`, for the reason every other command this build runs in a project repository carries them
/// — a `pre-commit` hook is a program the host would run on an agent's behalf. The identity is
/// [`crate::container::IDENTITY`], the pair a merge commit already carries, because a machine whose git has no
/// `user.name` (a fresh server, a container) would otherwise fail to write the commit at all.
pub fn install(repository: &Path, name: &str) -> Result<Installed, Error> {
    let path = repository.join(FILE);
    // `symlink_metadata`, so a link at that path is something rather than nothing and is not replaced: the file is
    // the project's, and this build writes one only where there is none.
    if std::fs::symlink_metadata(&path).is_ok() {
        return Ok(Installed::Present);
    }
    std::fs::write(&path, render(name, crate::projectimage::DEFAULT_RECIPE)).map_err(|error| {
        Error::Write {
            path: path.clone(),
            error: error.to_string(),
        }
    })?;
    commit(repository)?;
    Ok(Installed::Written)
}

/// Make a project: an empty repository on `master`, this file, and one commit.
///
/// `master` explicitly, because it is the branch `[merge] targets` names and the machine's `init.defaultBranch` must
/// not decide the branch a merge has to find. Nothing else is written: a project made here carries one file and one
/// commit, and the operator's next move is a session (or a clone over it).
///
/// A failure of any step is the caller's to undo: this function leaves what it made, and the route that calls it
/// removes the tree so the press is retryable.
pub fn create(projects_root: &Path, name: &str) -> Result<(), Error> {
    let root = worktree::repository_of(projects_root, name);
    std::fs::create_dir_all(&root).map_err(|error| Error::Write {
        path: root.clone(),
        error: error.to_string(),
    })?;
    worktree::git_run(&root, &["init", "--quiet", "-b", "master"]).map_err(Error::Git)?;
    // Unreachable through this function — the directory was just made — and not a branch to leave unhandled: a file
    // that appeared here is the project's, and the commit that carries it is already made.
    match install(&root, name)? {
        Installed::Written | Installed::Present => Ok(()),
    }
}

/// Remove a project tree this build made, because nothing that was there before it can be under that path.
///
/// Both writers of a project call it on a failure — `project add` for a clone that could not be given its file, the
/// app's create for a tree it could not finish — so the press and the command are retryable for the same reason: a name
/// nothing owns is not left in the way of the next attempt. An absent path is not an error.
pub fn discard(root: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(root) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Add the file and commit it, as one commit on the branch the repository has checked out.
fn commit(repository: &Path) -> Result<(), Error> {
    let mut prefix = vec!["-c".to_string(), "core.hooksPath=/dev/null".to_string()];
    prefix.push("-c".to_string());
    prefix.push("commit.gpgsign=false".to_string());
    for (key, value) in crate::container::IDENTITY {
        prefix.push("-c".to_string());
        prefix.push(format!("{key}={value}"));
    }
    let arguments = |subcommand: &[&str]| -> Vec<String> {
        let mut arguments = prefix.clone();
        arguments.extend(subcommand.iter().map(|argument| argument.to_string()));
        arguments
    };
    // `--` before the path, so a path can never be read as an option; only this one file is staged, so a clone whose
    // working tree carried something else is not swept into the commit.
    let add = arguments(&["add", "--", FILE]);
    worktree::git_run(repository, &borrowed(&add)).map_err(Error::Git)?;
    let commit = arguments(&["commit", "--quiet", "-m", COMMIT_MESSAGE]);
    worktree::git_run(repository, &borrowed(&commit)).map_err(Error::Git)?;
    Ok(())
}

/// One argument list as `&str`s, for [`worktree::git_run`]'s signature. Every argument here is a literal or a
/// `String` that outlives the call.
fn borrowed(arguments: &[String]) -> Vec<&str> {
    arguments.iter().map(String::as_str).collect()
}

/// Why the file could not be put in place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A path could not be written or made: the project's directory, or the file in it.
    Write { path: PathBuf, error: String },
    /// One `git` command did not answer 0.
    Git(GitError),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Write { path, error } => write!(f, "{}: {error}", path.display()),
            Self::Git(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch directory named for the test, made fresh and removed by the test that made it.
    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "holosmith-projectfile-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the scratch directory is creatable");
        path
    }

    /// Run one git command in `repository` and answer its trimmed stdout, failing the test rather than the caller.
    fn git(repository: &Path, arguments: &[&str]) -> String {
        worktree::git_run(repository, arguments).unwrap_or_else(|error| {
            panic!("git {arguments:?} in {}: {error}", repository.display())
        })
    }

    #[test]
    fn install_commits_the_file_once_and_leaves_a_file_that_is_already_there() {
        let root = scratch("install");
        let repository = root.join("repo");
        std::fs::create_dir_all(&repository).expect("the repository directory is creatable");
        git(&repository, &["init", "--quiet", "-b", "master"]);
        assert_eq!(
            install(&repository, "repo").expect("the write and its commit are one act"),
            Installed::Written
        );
        assert_eq!(
            std::fs::read_to_string(repository.join(FILE)).expect("the file is there"),
            render("repo", crate::projectimage::DEFAULT_RECIPE)
        );
        // One commit, holding the file, on the branch the repository has checked out.
        assert_eq!(
            git(&repository, &["rev-list", "--count", "HEAD"]),
            "1",
            "the file's commit is not one commit"
        );
        assert_eq!(
            git(&repository, &["show", "--name-only", "--format=", "HEAD"]).trim(),
            FILE
        );
        assert_eq!(
            git(&repository, &["symbolic-ref", "--short", "HEAD"]),
            "master"
        );
        // And a second install is not a second commit: the project's file is the one the first run wrote.
        std::fs::write(repository.join(FILE), "dockerfile = \"kept\"\n")
            .expect("the file is writable");
        assert_eq!(
            install(&repository, "repo").expect("an existing file is not a failure"),
            Installed::Present
        );
        assert_eq!(
            std::fs::read_to_string(repository.join(FILE)).expect("the file is there"),
            "dockerfile = \"kept\"\n",
            "install overwrote a file that was already there"
        );
        assert_eq!(git(&repository, &["rev-list", "--count", "HEAD"]), "1");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn create_makes_master_one_commit_and_the_file_and_nothing_else() {
        let root = scratch("create");
        create(&root, "fresh").expect("a new project is creatable");
        let project = root.join("fresh");
        assert_eq!(
            git(&project, &["symbolic-ref", "--short", "HEAD"]),
            "master",
            "the branch is `master` whatever the machine's init.defaultBranch says"
        );
        assert_eq!(
            git(&project, &["ls-tree", "--name-only", "-r", "HEAD"]),
            FILE,
            "a new project carries the file and nothing else"
        );
        assert_eq!(
            read(&project).expect("what create writes reads back"),
            ProjectFile::default()
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
