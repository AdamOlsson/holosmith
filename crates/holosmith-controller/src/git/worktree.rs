//! The session worktree: one git worktree and one branch per session, on the host.
//!
//! Spec item 1 names five host commands; this module is those five, the naming rule they share, and
//!  the read that says a repository must not be mounted at all:
//!
//! ```text
//! git worktree add -b agent/<id> <projects>/.worktrees/<id> HEAD
//! git rev-list --count <base_commit>..agent/<id>
//! git worktree remove --force <projects>/.worktrees/<id>
//! git branch -D agent/<id>
//! git worktree prune
//! ```
//!
//! **No fetch, anywhere.** The session branch is created from a commit the project repository already
//! has, so there is nothing to bring in from a remote and nothing here names one.
//!
//! Since the module also holds the readings that say a repository must not be mounted at all
//! ([`refuse`]): they are the same kind of question — what does this repository say about itself — and
//! they run before the first `worktree add`, so a refused create leaves nothing behind. They are not
//! one of the five commands, and they write nothing.
//!
//! Since the module also holds the sweep that takes what no row owns ([`registrations`], [`wip_ids`],
//! [`drop_wip`]): the startup reconcile asks it, and it is here because those are questions about the
//! repository and this is the module that runs git. A teardown keeps nothing: [`Worktree::remove`] takes the
//! directory, the registration, the branch and the WIP ref a previous release's snapshot left, because a delete
//! is never refused and the only thing a delete keeps is the session's record ([`crate::archive`]).
//!
//! Three things this module measured, and each of them is a bug if it is forgotten:
//!
//! - **Every path is absolute.** `git worktree add` resolves a relative `<path>` against the
//!   *repository*, not against the caller's working directory (git 2.43: `git -C repo worktree add
//!   ../x` lands inside the repository). `<projects_root>` is validated as an absolute path, so the
//!   path built here is absolute too.
//! - **`git worktree list --porcelain` prints the resolved path**, so a projects root reached through a
//!   symlink does not compare equal to the path this module built. The registration check canonicalises
//!   both sides for that reason.
//! - **The "already gone" answers are exits, not exceptions**: removing a worktree that is not
//!   registered exits 128 and deleting a branch that does not exist exits 1. Both mean teardown has
//!   nothing left to do, and `remove` asks the question *before* running either command rather than
//!   reading git's English.
//!
//! The module is synchronous and `std`-only: it runs one program and reads one answer. The Docker
//! backend calls it from a blocking task, because the provisioner is a `tokio` task and a subprocess in
//! one blocks a worker for as long as git takes.
//!
//! Nothing here logs. A failure answers a [`GitError`], whose sentence is what the row's
//! `status_reason` shows the operator.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The directory under the projects root that holds every session's worktree: `<projects>/.worktrees/<id>`.
pub const WORKTREES: &str = holosmith_core::project::WORKTREES_DIR;

/// The prefix of every session branch: `agent/<id>` (the glossary's **Session branch**).
pub const BRANCH_PREFIX: &str = "agent/";

/// The ref namespace a session's **WIP ref** lives under: `refs/holosmith/wip/<id>`.
///
/// Nothing in this build writes one — the snapshot that did retired, and a delete takes the ref away with
/// everything else the session named. The prefix is here because two things still read it: a teardown removes
/// the ref, and the startup sweep removes one whose row is gone. A machine that ran a previous release may
/// carry one for a session that release left behind, which is what the sweep is for.
pub const WIP_PREFIX: &str = "refs/holosmith/wip/";

/// One session's worktree, named but not necessarily made: the repository its branch lives in, the
/// directory the agent edits, and the branch the commit goes to.
///
/// A value rather than four arguments, because every operation the module offers is a question about
/// the same three paths, and because the branch name and the directory are derived from the session id
/// in exactly one place (`Session`'s own doc spells the same rule).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    /// 16 lowercase hex characters: what the branch, the directory and the WIP ref are named for.
    ///
    /// Kept as a field as well as the branch, because the WIP ref
    /// (`refs/holosmith/wip/<id>`) is the one name this struct does not carry in `branch` or `path`.
    pub id: String,
    /// `<projects_root>/<project>`: the repository the branch lives in, and where git runs.
    ///
    /// `project` is one path segment — the create validates it with `validate_project` before a row
    /// exists, so this path cannot leave the projects root.
    pub repository: PathBuf,
    /// `<projects_root>/.worktrees/<id>`: the session's files, and the container's `/work`.
    pub path: PathBuf,
    /// `agent/<id>`.
    pub branch: String,
}

impl Worktree {
    /// The worktree of session `id` in `project`, from the machine's projects root.
    ///
    /// `id` is 16 lowercase hex characters generated by the database (ADR-0011), so it is safe in a
    /// branch name and in a path; `project` is validated by the create. This function therefore does no
    /// validation of its own — it is the naming rule, not the guard.
    /// The rule itself is stated three times and only as text: this function, [`crate::backend::Step`]'s
    /// `Worktree` variant, and `GLOSSARY.md`'s **Worktree** entry.
    pub fn of(projects_root: &Path, project: &str, id: &str) -> Self {
        Self {
            id: id.to_string(),
            repository: repository_of(projects_root, project),
            path: projects_root.join(WORKTREES).join(id),
            branch: format!("{BRANCH_PREFIX}{id}"),
        }
    }

    /// Make the worktree, or adopt the one that is already there, and answer the commit its branch
    /// starts from.
    ///
    /// **Idempotent, because a provision is not a first provision.** The provisioner runs all four steps
    /// on every provision, and `POST /resume` re-provisions a session that was only stopped: its
    /// worktree, its branch and every commit on it are still there, and a step that could only ever run
    /// once would be a session that cannot be resumed (ADR-0022).
    ///
    /// `base` is the row's `base_commit` when it has one. It has to win over the branch's current head:
    /// a session that has committed three times must keep pointing `ahead` at where it *started*. Three
    /// states, and each one has its own command:
    ///
    /// 1. registered and branch present — nothing to do, and the answer says the worktree was
    ///    **adopted** rather than made: see [`Ensured::created`];
    /// 2. branch present, nothing registered (a teardown interrupted between its two commands) — attach
    ///    the existing branch, which keeps its commits, and that is an adoption too;
    /// 3. no branch — create it with `-b`, from `base` or (first provision) from `HEAD`.
    pub fn ensure(&self, base: Option<&str>) -> Result<Ensured, GitError> {
        let branch_exists = self.branch_exists()?;
        if self.registered()? {
            if branch_exists {
                return Ok(Ensured {
                    base_commit: match base {
                        Some(base) => base.to_string(),
                        None => self.run(&["rev-parse", &self.branch])?,
                    },
                    created: false,
                });
            }
            // A registration whose branch is gone is not a state this code makes; it is a repository
            // somebody edited. Recreating the worktree is what the operator asked for, and it is safe:
            // without the branch, the directory's files are the only copy of anything in it.
            self.run(&["worktree", "remove", "--force", &self.path_arg()])?;
        }
        let created = if branch_exists {
            self.run(&["worktree", "add", &self.path_arg(), &self.branch])?;
            false
        } else {
            self.run(&[
                "worktree",
                "add",
                "-b",
                &self.branch,
                &self.path_arg(),
                base.unwrap_or("HEAD"),
            ])?;
            true
        };
        Ok(Ensured {
            base_commit: match base {
                Some(base) => base.to_string(),
                None => self.run(&["rev-parse", &self.branch])?,
            },
            created,
        })
    }

    /// How many commits the branch has that `base_commit` does not: the story's second command.
    ///
    /// The story's own demonstration — "commit in it, see `ahead` increment" — is this number, and the
    /// surfaces that publish it are `GET /api/sessions/:id/changes` (spec item 12) and the delete sheet's own
    /// `GET /api/sessions/:id/commits`, which publishes it beside its `unmerged` count from one repository read
    /// rather than `…/changes`'s merge-tree and diff: a list endpoint that ran git per row would be a second data
    /// path over the same repository.
    pub fn ahead(&self, base_commit: &str) -> Result<u64, GitError> {
        let range = format!("{base_commit}..{}", self.branch);
        let text = self.run(&["rev-list", "--count", &range])?;
        text.parse().map_err(|_| GitError {
            command: self.command(&["rev-list", "--count", &range]),
            detail: format!("git printed {text:?}, which is not a count"),
        })
    }

    /// Remove every name this session has in the repository: the directory and its registration, the branch,
    /// and the WIP ref a snapshot left.
    ///
    /// **Nothing here asks whether the branch is worth keeping**, because a delete keeps nothing. A branch with
    /// commits no target has is deleted by the request that deleted the session, and the commit confirmation the
    /// operator saw is the whole of the warning they get. What survives a delete is the session's record under
    /// `<data>/archive` ([`crate::archive`]), and that record cannot restore a worktree: it is a log and pi's own
    /// transcript, not a copy of the repository.
    ///
    /// **A missing worktree is not an error, and neither is a missing branch, a missing ref or a missing project
    /// repository.** Teardown's job is to leave nothing behind, and a thing that is not there is nothing
    /// behind. This is not politeness: the delete flow keeps the row `deleting` when a backend fails
    /// (ADR-0023), so a teardown that refused over an already-absent directory would leave a session that
    /// can never be removed.
    ///
    /// A *directory* that exists but is not registered as a worktree is left alone: git will not remove
    /// it, and an orphan from a crashed run is the to prune. Every path this module drives leaves
    /// the registration clean, which is what that story starts from.
    pub fn remove(&self) -> Result<(), GitError> {
        if !self.repository.is_dir() {
            return Ok(());
        }
        if self.registered()? {
            self.run(&["worktree", "remove", "--force", &self.path_arg()])?;
        }
        if self.branch_exists()? {
            self.run(&["branch", "-D", &self.branch])?;
        }
        drop_wip(&self.repository, &self.id)?;
        // Last, and always: a registration whose directory a crash left behind is what `prune` is for.
        self.run(&["worktree", "prune"])?;
        Ok(())
    }

    /// Remove the directory and its registration, and **leave the branch**: the startup sweep's half.
    ///
    /// A branch is the work, and a branch whose row is gone is one an operator may still merge, so the sweep that
    /// takes what no row owns takes the directory and the registration and stops there. This is not `remove` with a
    /// flag: a delete destroys every name and a sweep may not, and two functions that say which is which are one
    /// place each rather than a parameter whose wrong answer is somebody's commit.
    pub fn unregister(&self) -> Result<(), GitError> {
        if !self.repository.is_dir() {
            return Ok(());
        }
        if self.registered()? {
            self.run(&["worktree", "remove", "--force", &self.path_arg()])?;
        }
        self.run(&["worktree", "prune"])?;
        Ok(())
    }

    /// Whether git has this path registered as a worktree of the repository.
    ///
    /// The path is compared after `canonicalize`, because `git worktree list --porcelain` prints the
    /// resolved path and a projects root may be reached through a symlink.
    ///
    /// Public, which asks the same question of the same repository from the changes view: a
    /// pruned worktree's directory can still be there, and every read inside it would then fail with "not a
    /// git repository". One question, one function — [`crate::git::changes`] does not spell it again.
    pub fn registered(&self) -> Result<bool, GitError> {
        let listing = self.run(&["worktree", "list", "--porcelain"])?;
        let ours = std::fs::canonicalize(&self.path).ok();
        for entry in listing
            .lines()
            .filter_map(|line| line.strip_prefix("worktree "))
        {
            let entry = Path::new(entry);
            if entry == self.path {
                return Ok(true);
            }
            if let Some(ours) = &ours
                && std::fs::canonicalize(entry).is_ok_and(|theirs| &theirs == ours)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether the branch exists in the repository.
    fn branch_exists(&self) -> Result<bool, GitError> {
        Ok(self.branch_head()?.is_some())
    }

    /// The commit `agent/<id>` points at, or `None` when there is no such branch.
    ///
    /// Public: the changes view's `head` is this commit, not the worktree's checkout, because
    /// `ahead`, `behind` and the file list are all about the branch.
    pub fn branch_head(&self) -> Result<Option<String>, GitError> {
        self.head_of(&self.branch_ref())
    }

    /// Whether the repository has a local branch called `branch`.
    ///
    /// The same question as [`Self::branch_head`] for a name the caller supplies, and the one the delete's read asks
    /// about `main` and `master`: a branch that is not there is not a target, and counting against it would be a git
    /// failure rather than the fact. The name is qualified with `refs/heads/`, so a tag of the same name cannot answer
    /// for a branch.
    pub fn has_branch(&self, branch: &str) -> Result<bool, GitError> {
        Ok(self.head_of(&format!("refs/heads/{branch}"))?.is_some())
    }

    /// The commit `reference` names, or `None` when there is no such ref.
    ///
    /// `rev-parse --verify --quiet` answers 1 for "no such ref" and prints nothing; any other failure is a real one
    /// and is reported, because a repository that cannot be read is not a missing ref.
    fn head_of(&self, reference: &str) -> Result<Option<String>, GitError> {
        let args = ["rev-parse", "--verify", "--quiet", reference];
        let output = self.output(&args)?;
        match output.status.code() {
            Some(0) => Ok(Some(
                String::from_utf8_lossy(&output.stdout).trim().to_string(),
            )),
            Some(1) => Ok(None),
            _ => Err(self.error(&args, &output)),
        }
    }

    /// How many of the branch's own commits no local branch `target` holds:
    /// `git rev-list --count refs/heads/agent/<id> --not refs/heads/<target> <base_commit>`.
    ///
    /// **The base commit is the exclusion that makes the number the session's.** Without it the count would include
    /// every commit the project had before this session started, and a session that committed nothing would warn about
    /// the project's own history. `--not` applies to both revisions after it, so what is counted is the branch's commits
    /// reachable from neither the target nor the base.
    ///
    /// **`target` is a local branch and nothing here fetches.** A commit landed on a remote's `main` and not pulled onto
    /// this machine is not on this repository's `main`, and this read does not go looking (ADR-0190). A caller asks
    /// [`Self::has_branch`] first: a target that does not exist is a git failure, not a count of zero.
    ///
    /// **Ancestry is strict.** A squash merge or a cherry-pick writes new commit ids, so the session's own commits stay
    /// unreachable from the target and still count; the target has the work but not these commits.
    pub fn unmerged(&self, base_commit: &str, target: &str) -> Result<u64, GitError> {
        let branch = self.branch_ref();
        let target = format!("refs/heads/{target}");
        let args = [
            "rev-list",
            "--count",
            &branch,
            "--not",
            &target,
            base_commit,
        ];
        let text = self.run(&args)?;
        text.parse().map_err(|_| GitError {
            command: self.command(&args),
            detail: format!("git printed {text:?}, which is not a count"),
        })
    }

    /// `refs/heads/agent/<id>`, the fully qualified name `rev-parse --verify` needs so that a branch name
    /// and a tag of the same name cannot be confused for one another.
    fn branch_ref(&self) -> String {
        format!("refs/heads/{}", self.branch)
    }

    /// The worktree's path as the argument git is given: absolute, as built by [`Self::of`].
    fn path_arg(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }

    /// Run one git command in the repository and answer its trimmed stdout; a non-zero exit is a failure.
    fn run(&self, args: &[&str]) -> Result<String, GitError> {
        git_run(&self.repository, args)
    }

    /// Spawn git in the repository. Only an inability to start it is checked here; the exit status is the
    /// caller's question, because "no such branch" is an answer and not a failure.
    fn output(&self, args: &[&str]) -> Result<std::process::Output, GitError> {
        git_output(&self.repository, args)
    }

    /// What git said about `args`, as the operator reads it: the command, then git's own last words.
    fn error(&self, args: &[&str], output: &std::process::Output) -> GitError {
        git_error(&self.repository, args, output)
    }

    /// The command as an operator would type it, for a failure's sentence.
    fn command(&self, args: &[&str]) -> String {
        git_command(&self.repository, args)
    }
}
/// The project repository `project` lives in, under the machine's projects root: `<projects>/<project>`.
///
/// A function rather than a second `join` at each site, because a create needs the repository *before* a
/// session — and the id [`Worktree::of`] would build a worktree from — exists.
///
/// `project` is one path segment: the create's `validate_project` is what keeps it inside the projects
/// root, so this is the naming rule and not the guard.
pub fn repository_of(projects_root: &Path, project: &str) -> PathBuf {
    projects_root.join(project)
}

/// Whether `repository` holds a commit object `commit` names.
///
/// `commit` must be a full hexadecimal object id: 40 characters for SHA-1 or 64 for SHA-256.
/// Anything else — including an abbreviated hash or a string beginning with `-` — is not a commit
/// this repository has, and git is not run for it. That validation before argv is what keeps an
/// update report's commit from becoming a git option or an argument injection.
///
/// No fetch: the answer is about the repository's own object store, which is what a session branch
/// can start from.
pub fn has_commit(repository: &Path, commit: &str) -> Result<bool, GitError> {
    if !is_full_commit(commit) {
        return Ok(false);
    }
    let revision = format!("{commit}^{{commit}}");
    let args = ["rev-parse", "--verify", "--quiet", revision.as_str()];
    let output = git_output(repository, &args)?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(git_error(repository, &args, &output)),
    }
}

/// A full 40- or 64-character hexadecimal commit id: the report's shape and the validation that
/// must pass before `git rev-parse` sees the string as an argument.
fn is_full_commit(commit: &str) -> bool {
    (commit.len() == 40 || commit.len() == 64)
        && commit.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Why a project's session must not start: its repository may not be mounted into a container (spec item 1), or
/// the recipe its sessions' image is built from cannot become one.
///
/// Three mount refusals the spec names, plus the fourth answer that is not a policy: a repository git cannot
/// read has not been checked at all, and saying it may be mounted would be a lie. The fifth is the image's
/// ([`crate::projects::projectimage`]): a project's sessions run the recipe its own `holosmith.toml` names
/// (`docker/Dockerfile` by default), and a create that cannot turn it into a tag is refused here rather than by a
/// `docker run` three steps later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// `<project>/.git` is not a directory: a linked worktree, a submodule checkout, or no checkout.
    NotADirectory,
    /// The repository has submodules, whose hooks would live under `.git/modules` inside the mount.
    SubmodulesPresent,
    /// `extensions.worktreeConfig` is on, which would let the agent write a per-worktree config.
    WorktreeConfigEnabled,
    /// `git` could not read the repository, so nothing about it can be promised.
    Unreadable(GitError),
    /// The project's recipe cannot become the image its sessions run: not a file, empty, unreadable, or a project
    /// name Docker cannot spell as a repository.
    UnusableImage(crate::projects::projectimage::Unusable),
}

/// The one `git` reading the refusal rules make: the repository's own answer about
/// `extensions.worktreeConfig`.
///
/// **`--local` is load-bearing.** `git config --get` without a scope reads system, global and local
/// merged, so a `extensions.worktreeConfig = true` in the service user's `~/.gitconfig` would refuse every
/// project on the machine — and `extensions.*` is a repository-format key that git itself honours only from
/// the repository's own config. `--type=bool` so git's spellings (`true`, `yes`, `on`, `1`) all answer one
/// word.
const CONFIG_READ: &[&str] = &[
    "config",
    "--local",
    "--type=bool",
    "--get",
    "extensions.worktreeConfig",
];

/// Whether `repository` may be mounted into a session's container, and why not when it may not
///
///
/// The checks are spec item 1's, and they run in that order — the cheapest and most fundamental first:
///
/// - **`.git` is a directory.** A `.git` *file* means the checkout is a linked worktree or a submodule,
///   whose repository lives somewhere this mount would not cover.
/// - **No submodules.** `.gitmodules` is the declaration and `.git/modules` is the initialized copy; the
///   spec's hole is the hooks under the latter, and an agent holding `.gitmodules` and a writable
///   `.git/modules` can reach them by initialising a submodule itself. Either one refuses.
/// - **`extensions.worktreeConfig` is off.** With it on, git reads a per-worktree config file that lives
///   in the worktree — the directory the agent owns — so the repository's settings stop being
///   host-only.
///
/// One `git` read, not three: the first two are filesystem facts and the third is `git config`. Everything
/// here is read-only, and this is called **before** the first `worktree add`, so a refused create leaves no
/// row, no directory and no branch behind.
pub fn refuse(repository: &Path) -> Result<(), Refusal> {
    if !repository.join(".git").is_dir() {
        return Err(Refusal::NotADirectory);
    }
    if repository.join(".gitmodules").exists() || repository.join(".git").join("modules").exists() {
        return Err(Refusal::SubmodulesPresent);
    }
    // `--type=bool` so git's own spellings (`true`, `yes`, `on`, `1`) all answer one word. An unset key
    // exits 1 with no output, which is the common case and not a failure; anything else means the
    // repository could not be read.
    let output = git_output(repository, CONFIG_READ).map_err(Refusal::Unreadable)?;
    let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
    match output.status.code() {
        Some(0) if value == "true" => Err(Refusal::WorktreeConfigEnabled),
        Some(0) | Some(1) => Ok(()),
        _ => Err(Refusal::Unreadable(git_error(
            repository,
            CONFIG_READ,
            &output,
        ))),
    }
}

/// The projects a projects root holds, by name: the directories a create's repository refusals accept.
///
/// One spelling for the two readers of the same answer — `holosmith project list`, which prints it, and
/// `GET /api/projects`, which answers it as JSON — because a name the command prints and a name the form offers are
/// one question: *can a session be created here?*
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Projects {
    /// The names, sorted: `.worktrees` is not one (it holds every session's worktree, not a repository of its own),
    /// a directory a create would refuse is not one, and a name that is not UTF-8 is not one — it cannot be typed into
    /// the form either.
    pub names: Vec<String>,
    /// The name and git's words for every name git could not be asked about, sorted.
    ///
    /// These **are** in [`names`](Self::names): nothing about the repository is known either way, so dropping one
    /// silently would be a claim the read did not make. `holosmith project list` prints the pair and exits 1, and the
    /// route logs it and answers the name.
    pub unreadable: Vec<(String, String)>,
}

/// The projects `projects_root` holds. An absent root is an empty list and not a failure: the first `project add`
/// makes the directory.
pub fn projects(projects_root: &Path) -> std::io::Result<Projects> {
    let entries = match std::fs::read_dir(projects_root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Projects::default());
        }
        Err(error) => return Err(error),
    };
    let mut listing = Projects::default();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if name == WORKTREES {
            continue;
        }
        match refuse(&path) {
            Ok(()) => listing.names.push(name.to_string()),
            // The three repository shapes a create refuses: the repository is there and one of the holes it will not
            // mount, so it is not a name the form can use and printing it would be a name that fails one step later.
            Err(
                Refusal::NotADirectory
                | Refusal::SubmodulesPresent
                | Refusal::WorktreeConfigEnabled,
            ) => {}
            // Not a refusal: git could not be asked, so nothing about this repository is known either way.
            Err(Refusal::Unreadable(error)) => {
                listing
                    .unreadable
                    .push((name.to_string(), error.to_string()));
                listing.names.push(name.to_string());
            }
            // And the recipe's cannot come from `refuse` at all: it is `projectimage::resolve`'s question, asked where
            // a session is created. A name this list prints is one a create may still refuse for its recipe, which is
            // `doctor`'s line to say and not this list's.
            Err(Refusal::UnusableImage(_)) => listing.names.push(name.to_string()),
        }
    }
    listing.names.sort();
    listing.unreadable.sort();
    Ok(listing)
}

/// The id of every WIP ref `repository` carries: the `<id>` in `refs/holosmith/wip/<id>`.
///
/// The startup reconcile's second reader. A ref whose id no row names is one a delete could not reach — a
/// crash between a repository's write and a row's — and the sweep takes it: a delete removes every name a
/// session had, so a name nothing owns is work left behind. A name that is not 16 hex characters is not this
/// build's and is not reported at all.
pub fn wip_ids(repository: &Path) -> Result<Vec<String>, GitError> {
    let listing = git_run(
        repository,
        &["for-each-ref", "--format=%(refname)", WIP_PREFIX],
    )?;
    let mut ids: Vec<String> = listing
        .lines()
        .filter_map(|line| line.trim().strip_prefix(WIP_PREFIX))
        .filter(|id| crate::state::sessions::is_id(id))
        .map(str::to_string)
        .collect();
    ids.sort();
    Ok(ids)
}

/// Delete the WIP ref `id` names in `repository`, answering whether there was one.
///
/// `git update-ref -d` on a ref that is not there exits 0 and says nothing, so existence is asked first: the
/// answer is what tells a teardown's log line whether it removed anything, and `false` is not a failure.
pub fn drop_wip(repository: &Path, id: &str) -> Result<bool, GitError> {
    if !repository.is_dir() {
        return Ok(false);
    }
    let reference = format!("{WIP_PREFIX}{id}");
    let verify = ["rev-parse", "--verify", "--quiet", reference.as_str()];
    let output = git_output(repository, &verify)?;
    match output.status.code() {
        Some(0) => {}
        Some(1) => return Ok(false),
        _ => return Err(git_error(repository, &verify, &output)),
    }
    git_run(repository, &["update-ref", "-d", &reference])?;
    Ok(true)
}

/// Every worktree path `repository` registers, in git's own (resolved) spelling.
///
/// The startup reconcile's reader. A directory under `<projects>/.worktrees/` that no row owns is an orphan,
/// and whether a repository registered it decides how it goes: a registered one is taken with
/// `git worktree remove` (which cleans the administrative entry too), an unregistered one is left to the
/// filesystem because nothing registered anything.
///
/// A path is printed raw and unquoted by `--porcelain`, which is why the caller
/// compares canonicalised parents rather than trusting one spelling of the projects root.
///
/// Since this is [`checkouts`] with the branches dropped: one parser of one command, because a second
/// one would be a second answer to "what does git's listing say".
pub fn registrations(repository: &Path) -> Result<Vec<PathBuf>, GitError> {
    Ok(checkouts(repository)?
        .into_iter()
        .map(|checkout| checkout.path)
        .collect())
}

/// One checkout git has registered for a repository, and the branch it has checked out.
///
/// `branch` is the **short** name (`main`, not `refs/heads/main`), because that is the word the rest of the
/// build uses — the config's `[merge] targets` and the request's `target` — and `None` means the checkout holds
/// a detached HEAD, which is not a branch and therefore cannot be "the target checked out somewhere".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    /// The path git printed, which `--porcelain` prints resolved and unquoted.
    pub path: PathBuf,
    /// The branch this checkout has checked out, or `None` when its HEAD is detached.
    pub branch: Option<String>,
    /// Whether git calls this registration **prunable**: the directory is gone and `git worktree prune` has not
    /// run yet.
    ///
    /// A field rather than a filter, because the two readers want different things from it: the startup sweep
    /// wants every registration it can compare against the filesystem, and the merge wants only the ones with a
    /// **working tree**. A prunable registration has none, so refusing a merge because the target is "checked
    /// out" there would refuse for a reason that is not true — the merge goes through the ref instead, and
    /// the landmine is exactly such a registration.
    pub prunable: bool,
}

/// Every checkout `repository` registers, with the branch each one holds.
///
/// `git worktree list --porcelain` prints one block per checkout — `worktree <path>`, `HEAD <sha>`, then
/// either `branch refs/heads/<name>` or `detached`, and `prunable <reason>` when the directory is gone —
/// separated by a blank line. The merge needs the *branch*, which [`registrations`] throws away: "is the target
/// checked out anywhere" and, if so, "where" are one question, and the answer decides whether the target is
/// updated in a working tree or through the ref.
///
/// A block carries a branch only when it has one, and `prunable` only when git says so, so the walk keeps the
/// latest `worktree` line and fills the rest of its own block. `locked` and a checkout's own `HEAD` are ignored:
/// neither answers a question this build asks of one.
pub fn checkouts(repository: &Path) -> Result<Vec<Checkout>, GitError> {
    let listing = git_run(repository, &["worktree", "list", "--porcelain"])?;
    Ok(parse_checkouts(&listing))
}

/// The listing's blocks as [`Checkout`]s — split out so the shapes git prints are testable with no repository.
fn parse_checkouts(listing: &str) -> Vec<Checkout> {
    let mut found: Vec<Checkout> = Vec::new();
    for line in listing.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            found.push(Checkout {
                path: PathBuf::from(path),
                branch: None,
                prunable: false,
            });
        } else if let Some(reference) = line.strip_prefix("branch ")
            && let Some(checkout) = found.last_mut()
        {
            checkout.branch = reference.strip_prefix("refs/heads/").map(str::to_string);
        } else if line.starts_with("prunable ")
            && let Some(checkout) = found.last_mut()
        {
            checkout.prunable = true;
        }
    }
    found
}

// The four functions below are the crate's one way to spawn git: `Command::new("git")` appears here and
// nowhere else in `src/`, which is why the changes view calls them into this module rather
// than writing a fifth `-C` and a fifth error sentence. They are `pub(crate)` and not `pub` because the
// `GitError` sentence they build is an operator's, not an API's.

/// Run one git command in `repository` and answer its trimmed stdout; a non-zero exit is a failure.
pub(crate) fn git_run(repository: &Path, args: &[&str]) -> Result<String, GitError> {
    let output = git_output(repository, args)?;
    if !output.status.success() {
        return Err(git_error(repository, args, &output));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Spawn git in `repository`. Only an inability to start it is checked here; the exit status is the
/// caller's question, because "no such branch" is an answer and not a failure.
pub(crate) fn git_output(
    repository: &Path,
    args: &[&str],
) -> Result<std::process::Output, GitError> {
    Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(args)
        .output()
        .map_err(|error| GitError {
            command: git_command(repository, args),
            detail: format!("git is not runnable ({error}): install git 2.38 or newer"),
        })
}

/// What git said about `args`, as the operator reads it: the command, then git's own last words.
pub(crate) fn git_error(
    repository: &Path,
    args: &[&str],
    output: &std::process::Output,
) -> GitError {
    git_error_from(git_command(repository, args), &output.stderr, output.status)
}

/// The same sentence for a caller that read git's streams itself instead of collecting an [`Output`].
///
/// `changes::run_patch` is that caller: a patch is bounded rather than buffered, so its stdout is consumed in
/// chunks and stderr on its own thread, and there is no `Output` to hand over. One spelling of "what git said"
/// is what keeps a failure's sentence the same whichever reader reported it.
///
/// [`Output`]: std::process::Output
pub(crate) fn git_error_from(
    command: String,
    stderr: &[u8],
    status: std::process::ExitStatus,
) -> GitError {
    let said = String::from_utf8_lossy(stderr);
    let detail = said.trim();
    GitError {
        command,
        detail: if detail.is_empty() {
            format!("git exited {status} without saying why")
        } else {
            detail.to_string()
        },
    }
}

/// The command as an operator would type it, for a failure's sentence.
pub(crate) fn git_command(repository: &Path, args: &[&str]) -> String {
    format!("git -C {} {}", repository.display(), args.join(" "))
}

/// What one [`Worktree::ensure`] did.
///
/// Two answers, because two readers need different halves: the provisioner wants the base commit (for the
/// row) and whether the worktree is this provision's doing (for the undo, see [`Provisioned`]'s
/// `undoable`), and the changes sheet wants the base alone.
///
/// [`Provisioned`]: crate::backend::Provisioned
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ensured {
    /// The commit the branch starts from: the one this provision was told to use, or the one it found.
    pub base_commit: String,
    /// `false` when the worktree — and every commit on it — was the session's before this call. A step
    /// that only adopted has nothing to take back.
    pub created: bool,
}

/// Why a git command did not do what was asked.
///
/// Two parts, because both are the operator's: `command` is what ran (the repository and the arguments,
/// so a session's failure names its own project) and `detail` is git's answer. The sentence reaches the
/// row's `status_reason`, so it is written to be read rather than parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitError {
    pub command: String,
    pub detail: String,
}

impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.command, self.detail)
    }
}

impl std::error::Error for GitError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_worktree_config_read_is_local_and_typed() {
        // Two facts and both are the rule: without `--local` a global `extensions.worktreeConfig` would
        // refuse every project on the machine (and git itself honours the key only from the repository's
        // own config), and without `--type=bool` git's spellings (`on`, `yes`, `1`) would each need an arm.
        // A behavioural test cannot set this process's global git config: `std::env::set_var` is `unsafe`
        // in edition 2024 and this crate denies `unsafe`, so the spelling is what is pinned.
        assert_eq!(
            CONFIG_READ[1], "--local",
            "the read is not the repository's"
        );
        assert_eq!(CONFIG_READ[2], "--type=bool", "the read is not typed");
        assert_eq!(
            CONFIG_READ[CONFIG_READ.len() - 1],
            "extensions.worktreeConfig"
        );
    }

    #[test]
    fn an_invalid_commit_shape_is_refused_before_git_runs() {
        // A repository path that is not there makes any git invocation fail; the invalid shapes
        // answer Ok(false) instead, which is what proves the validation runs before argv.
        let missing = Path::new("/nonexistent-holosmith-repository");
        let valid = "0123456789abcdef0123456789abcdef01234567";
        let short = &valid[..39];
        let long = format!("{valid}0");
        for commit in [
            "",
            "abc",
            "abc1234",
            "not-a-commit",
            "--upload-pack=evil",
            short,
            long.as_str(),
        ] {
            assert_eq!(
                has_commit(missing, commit),
                Ok(false),
                "{commit:?} reached git"
            );
        }
        let sha256 = "0123456789abcdef".repeat(4);
        assert!(is_full_commit(&sha256));
        assert!(is_full_commit(valid));
    }

    #[test]
    fn the_three_block_shapes_git_prints_are_read_apart() {
        // One listing, hand-written in the shape git 2.43 prints (measured): the project's checkout on a
        // branch, a session's worktree on another, a detached checkout, and a **prunable** registration — a
        // directory that is gone and has not been pruned. The last is the one that matters to the merge: a
        // `409 target_checked_out` there would refuse for a reason that is not true, so the flag has to survive
        // the parse rather than be assumed absent.
        let listing = "worktree /projects/holosmith\nHEAD 0123456\nbranch refs/heads/main\n\n\
                       worktree /projects/.worktrees/abc\nHEAD 789abcd\nbranch refs/heads/agent/abc\n\n\
                       worktree /projects/elsewhere\nHEAD fedcba9\ndetached\n\n\
                       worktree /projects/gone\nHEAD 1234567\nbranch refs/heads/trunk\nprunable gitdir file \
                       points to non-existent path\n\n";
        let found = parse_checkouts(listing);
        assert_eq!(found.len(), 4, "{found:?}");
        assert_eq!(found[0].path, PathBuf::from("/projects/holosmith"));
        assert_eq!(found[0].branch.as_deref(), Some("main"));
        assert!(!found[0].prunable);
        assert_eq!(found[1].branch.as_deref(), Some("agent/abc"));
        assert_eq!(found[2].branch, None, "a detached checkout has no branch");
        assert!(!found[2].prunable, "the flag leaked from another block");
        assert_eq!(found[3].branch.as_deref(), Some("trunk"));
        assert!(found[3].prunable, "the prunable block lost its flag");
    }
}
