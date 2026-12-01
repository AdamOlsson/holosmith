//! The release tree: `releases/<tag>/` and the `current` symlink systemd runs (spec item 10).
//!
//! Item 10's first paragraph is the whole of this module: "releases live in `releases/<tag>/` with a `current`
//! symlink that systemd runs". Three facts follow, and each is a decision this file owns:
//!
//! * **Where.** The release tree is `<root>/releases`, inside the one directory a machine has (ADR-0086): the
//!   service user owns it, so a run of `scripts/deploy.sh` writes plain files and needs no privilege for the tree.
//! * **What a release is.** Two files, `holosmith` and `holosmith.sha256`, which are exactly the two files a
//!   build leaves side by side ([`crate::builder::BINARY`] and [`crate::builder::DIGEST`]). The directory's
//!   name is the tag the binary itself reports (`version`'s `git_tag`), so a release directory cannot be named
//!   after a different build than the one inside it — and one tag holding two binaries is refused rather than
//!   overwritten ([`crate::builder::Placement`]'s rule, one level out).
//! * **How it is switched.** `current` is a **relative** symlink (`releases/<tag>`), so the tree stays relocatable,
//!   and the switch is one `rename` of a link created beside it — never an edit in place and never a
//!   remove-then-create (acceptance bullet for, and the reason a promotion's switch is one syscall).
//!
//! # What the layout means
//!
//! Two facts follow from "releases side by side with one live pointer", and they are all here because they are all
//! statements about the tree:
//!
//! * **Which one is running.** [`running_tag`] answers, from the *path of the running file*, which release directory it
//!   came out of; `holosmith version` reports it as `release`, and `std::env::current_exe` resolves the `current`
//!   symlink, so a binary systemd started through the link reports the release it is really in.
//! * **Whether the unit can start.** `doctor`'s release finding asks [`Release::live`] and [`unit_executable`] together,
//!   because a `current` the unit executes through and that resolves to nothing is a machine systemd cannot start.
//!
//! **Nothing here writes.** The tree, its releases, the prune and the switch are `scripts/deploy.sh`'s phases — the
//! script is the machine's whole lifecycle and the one writer of this layout — so what survives here is the reading
//! half: [`Release::live`], [`Release::history`] and [`running_tag`], which `doctor`, the update route and `version` ask
//! through it.
//!
//! Nothing here starts a process or reads a database: a release tree is directories, two files and one symlink.

use std::path::{Path, PathBuf};

use crate::paths::Root;

/// The directory the releases live in, under the root: `<root>/releases`.
pub const RELEASES: &str = "releases";

/// The symlink systemd executes through.
pub const CURRENT: &str = "current";

/// A release's binary, and its digest: [`crate::builder`]'s two names, because a release directory holds the two
/// files a build produces side by side.
pub const BINARY: &str = crate::builder::BINARY;
pub const DIGEST: &str = crate::builder::DIGEST;

/// One machine's release tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// `<root>/releases`.
    root: PathBuf,
}

impl Release {
    /// The tree of the [`Root`] a run was given: the root itself, with `releases/` and `current` under it.
    pub fn of(root: &Root) -> Self {
        Self::at(root.path())
    }

    /// The tree at an explicit path, which is what the tests drive.
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// `<root>/releases`.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `<root>/releases`.
    pub fn releases(&self) -> PathBuf {
        self.root.join(RELEASES)
    }

    /// The symlink's own path: `<root>/current`.
    pub fn current(&self) -> PathBuf {
        self.root.join(CURRENT)
    }

    /// `releases/<tag>`: one release's directory.
    pub fn dir_of(&self, tag: &str) -> PathBuf {
        self.releases().join(tag)
    }

    /// The binary a release's directory holds.
    pub fn binary(&self, tag: &str) -> PathBuf {
        self.dir_of(tag).join(BINARY)
    }

    /// The link's target, exactly as it was written (relative, unless an operator made it absolute).
    ///
    /// Verbatim rather than resolved, because the rollback writes this value back: a link an operator pointed at
    /// an absolute path is theirs, and replacing it with a relative one would be a change nobody asked for.
    pub fn link(&self) -> Option<PathBuf> {
        std::fs::read_link(self.current()).ok()
    }

    /// The tag a link target names, when it is one of this tree's own.
    ///
    /// The only shape accepted is [`RELEASES`]`/<tag>` (or the same through an absolute path): a link to anywhere
    /// else is an operator's, and `scripts/deploy.sh`'s rollback mode refuses rather than guessing what "the previous
    /// release" means.
    pub fn tag_of(&self, link: &Path) -> Option<String> {
        let rest = if link.is_absolute() {
            link.strip_prefix(&self.root).ok()?.to_path_buf()
        } else {
            link.to_path_buf()
        };
        let rest = rest.strip_prefix(RELEASES).ok()?;
        let tag = rest.to_str()?;
        (!tag.is_empty() && tag_problem(tag).is_none()).then(|| tag.to_string())
    }

    /// Every release this tree holds, **newest first**.
    ///
    /// This is the tree's one *order*, and it is the order the releases were **written onto this machine**: a
    /// directory's modification time, which the kernel sets when `scripts/deploy.sh`'s release phase creates it (and
    /// refreshes when a re-promotion rewrites the same bytes' digest). A directory whose name is not one path segment,
    /// or that holds no `holosmith` binary, is not a release and is skipped — a release a rollback cannot start is not a
    /// place to go back to.
    ///
    /// It is deliberately **not** a name order. A release directory is named after `git describe`'s answer
    /// (`f2b3886-dirty`, `0.1.0-3-gabc1234`), so sorting by name would put a hash above a version tag and a rollback
    /// would walk into whichever build happened to sort next. Two entries written in the same instant are ordered by
    /// tag, so the order is total and two runs of this function agree about it.
    ///
    /// The pruning keeps the newest N of this list, and it is `scripts/deploy.sh`'s prune phase that does it: the order
    /// lives here rather than in a verb because a reader of the tree is what a reader asks, and the script reads this
    /// one through `doctor` and through its own `release_order`.
    pub fn history(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(self.releases()) else {
            return Vec::new();
        };
        let mut found: Vec<(std::time::SystemTime, String)> = Vec::new();
        for entry in entries.flatten() {
            let Some(tag) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if tag_problem(&tag).is_some() {
                continue;
            }
            let path = entry.path();
            if !path.join(BINARY).is_file() {
                continue;
            }
            let Ok(modified) = std::fs::metadata(&path).and_then(|meta| meta.modified()) else {
                continue;
            };
            found.push((modified, tag));
        }
        found.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1)));
        found.into_iter().map(|(_, tag)| tag).collect()
    }

    /// The binary systemd executes: `<root>/current/holosmith`, when the tree is live.
    ///
    /// The **path through the link**, not the directory it resolves to, because that is the whole point of the
    /// layout: systemd re-resolves `current` at every (re)start, so a switch is what a restart picks up. `None` is
    /// a tree with no `current`, or one whose link names no binary — a machine that has not promoted yet.
    pub fn live(&self) -> Option<PathBuf> {
        let link = self.link()?;
        let tag = self.tag_of(&link)?;
        self.binary(&tag)
            .is_file()
            .then(|| self.current().join(BINARY))
    }
}

/// The release tag the **running file** is in: `<tree>/releases/<tag>/holosmith` answers `Some(tag)`.
///
/// The fact is about the *path the process was started from*, not about a build: a hand-seeded
/// `releases/one/holosmith` (a copy of any binary, which is what the gate's fixtures are) reports `one`, while the
/// same file's `git_tag` is the tag it was built from. That difference is the point — a release directory's name is
/// what a promotion chose, and it is the name `current`, `releases/` and a rollback all speak in.
///
/// On Linux `std::env::current_exe()` reads `/proc/self/exe`, which the kernel resolves, so a binary systemd started
/// through `current/holosmith` reports the release directory it is really in rather than the link. The rule itself is
/// pure and takes a path, so its arms are a unit test's: the file is named `holosmith` ([`BINARY`]), its parent passes
/// [`tag_problem`], and its grandparent is named [`RELEASES`]. Anything else — a binary in `dist/`, a file beside a
/// release — is `None`, which the CLI prints as `-`.
///
/// Nothing is read from the disk: naming a release is a path's shape, and a `version` that stat'ed its own tree would
/// answer a question the operator did not ask.
pub fn running_tag(exe: &Path) -> Option<String> {
    if exe.file_name()?.to_str()? != BINARY {
        return None;
    }
    let dir = exe.parent()?;
    let tag = dir.file_name()?.to_str()?;
    if tag_problem(tag).is_some() {
        return None;
    }
    (dir.parent()?.file_name()?.to_str()? == RELEASES).then(|| tag.to_string())
}

/// Why `tag` cannot name a release directory, or `None` when it can.
///
/// One path segment and nothing else: a tag is `git describe`'s answer and may legitimately carry `v`, `.`, `-` and
/// a short hash, but a `/` in it would put the release somewhere else in the tree, and `.`/`..` would name a
/// directory that is not a release at all. A leading `-` is refused too, because the tag is printed and passed to
/// nothing today — and a value that looks like a flag is a habit worth not starting.
pub fn tag_problem(tag: &str) -> Option<String> {
    if tag.is_empty() {
        return Some(
            "the candidate reports an empty git tag, so its release directory would have no name: build it from a \
             tree `git describe` can answer for, or tag the commit the candidate was built from (item 10's \
             `releases/<tag>/`)"
                .to_string(),
        );
    }
    if tag == "." || tag == ".." || tag.starts_with('-') {
        return Some(format!(
            "the candidate reports the git tag {tag:?}, which cannot name a release directory: a release is \
             `releases/<tag>/` and the tag has to be one path segment that is not `-`, `.` or `..`"
        ));
    }
    let clean = tag.chars().all(|character| {
        character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_' | '+')
    });
    if !clean || tag.contains('/') {
        return Some(format!(
            "the candidate reports the git tag {tag:?}, and a release directory's name has to be one path \
             segment of letters, digits, `.`, `-`, `_` and `+`: a tag with a `/` in it would put the release \
             somewhere else in the tree (item 10's `releases/<tag>/`)"
        ));
    }
    None
}

/// The program a unit file's `ExecStart=` names.
///
/// One reader whose callers must agree about one fact — what is systemd actually running — and the unit is where
/// that fact lives: `scripts/deploy.sh`'s `unit_text` renders `ExecStart=<root>/current/holosmith serve` from
/// `scripts/deploy/holosmith.service.in`, so a reader of the unit and a writer of it are talking about the same path.
///
/// The first word after the key, which is systemd's own rule (the rest are arguments). A leading `-`, `@`, `+` or
/// `!` is systemd's "ignore failure"/"argv[0]"/"privileged"/"credentials" marker and is stripped, because a unit an
/// operator edited by hand may carry one and the program is still the program. `ExecStartPre=` is a different key
/// and does not match: the comparison is on the whole `ExecStart=` prefix.
pub fn unit_executable(text: &str) -> Option<PathBuf> {
    let value = text
        .lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix("ExecStart="))?;
    let program = value.trim_start_matches(['-', '@', '+', '!']).trim();
    let first = program.split_whitespace().next()?;
    (!first.is_empty()).then(|| PathBuf::from(first))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_is_one_path_segment() {
        for tag in [
            "v0.1.0",
            "0.1.0-3-gabc1234",
            "v0.1.0-dirty",
            "release_1",
            "1.2.3+build",
        ] {
            assert_eq!(tag_problem(tag), None, "{tag}");
        }
        for tag in ["", ".", "..", "-rf", "a/b", "a b", "a\tb", "näme"] {
            assert!(tag_problem(tag).is_some(), "{tag:?} was accepted");
        }
    }

    #[test]
    fn the_exec_start_is_read_and_the_pre_line_is_not() {
        // The shape `scripts/deploy/`'s template renders: `ExecStart=<root>/current/holosmith serve --config <file>`.
        let unit = "[Unit]\nDescription=Holosmith\n\n[Service]\nExecStart=/var/lib/holosmith/current/holosmith serve \
                     --config /etc/holosmith/holosmith.toml\n";
        assert_eq!(
            unit_executable(unit),
            Some(PathBuf::from("/var/lib/holosmith/current/holosmith")),
            "the path through `current` is what the unit names and what a promotion reads back"
        );
        assert_eq!(
            unit_executable("[Service]\nExecStart=/opt/holosmith/current/holosmith serve\n"),
            Some(PathBuf::from("/opt/holosmith/current/holosmith"))
        );
        assert_eq!(
            unit_executable("ExecStartPre=/usr/local/bin/holosmith doctor --quick\n"),
            None,
            "`ExecStartPre=` is a different key"
        );
        // systemd's four prefixes, and a unit with no ExecStart at all.
        assert_eq!(
            unit_executable("ExecStart=+/usr/bin/x serve"),
            Some(PathBuf::from("/usr/bin/x"))
        );
        assert_eq!(unit_executable("[Unit]\nDescription=x\n"), None);
        assert_eq!(unit_executable("ExecStart=\n"), None);
    }

    /// A tree under a temporary directory, removed on drop: the tests below measure real directories' mtimes.
    struct Tree(PathBuf);

    impl Tree {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("holosmith-release-{label}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(path.join(RELEASES)).expect("a temporary release tree");
            Self(path)
        }

        fn release(&self) -> Release {
            Release::at(&self.0)
        }

        /// Put one release in the tree with an explicit mtime, so the order is the test's and not the clock's — the
        /// two files a deploy's release phase writes, by hand: this module reads them and writes neither.
        fn write(&self, tag: &str, seconds: u64) {
            let release = self.release();
            let dir = release.dir_of(tag);
            std::fs::create_dir_all(&dir).expect("the release directory");
            std::fs::write(dir.join(BINARY), b"not a real binary").expect("the release's binary");
            std::fs::write(dir.join(DIGEST), format!("{}  {BINARY}\n", "0".repeat(64)))
                .expect("the release's digest");
            set_mtime(&dir, seconds);
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Set a directory's own mtime, which is the fact [`Release::history`] orders by.
    fn set_mtime(path: &Path, seconds: u64) {
        let directory = std::fs::File::open(path).expect("the directory is open");
        let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
        directory.set_modified(when).expect("the mtime is set");
    }

    #[test]
    fn the_history_is_the_order_the_releases_were_written_in() {
        let tree = Tree::new("history");
        tree.write("v0.1.0", 1_000);
        tree.write("f2b3886-dirty", 3_000);
        tree.write("0.1.0-3-gabc1234", 2_000);
        // A name order is not the order: sorted by name this would be `0.1.0-3-gabc1234`, `f2b3886-dirty`,
        // `v0.1.0`, and a rollback would walk into a hash.
        assert_eq!(
            tree.release().history(),
            vec![
                "f2b3886-dirty".to_string(),
                "0.1.0-3-gabc1234".to_string(),
                "v0.1.0".to_string()
            ]
        );
    }

    #[test]
    fn a_directory_that_is_not_a_release_is_not_in_the_history() {
        let tree = Tree::new("skipped");
        tree.write("real", 1_000);
        // A directory whose name cannot be a tag, one that holds no binary, and one that is a plain file.
        std::fs::create_dir_all(tree.release().releases().join("a b")).expect("a directory");
        std::fs::create_dir_all(tree.release().releases().join("empty")).expect("a directory");
        std::fs::write(tree.release().releases().join("stray.txt"), b"").expect("a file");
        assert_eq!(tree.release().history(), vec!["real".to_string()]);
    }

    #[test]
    fn two_releases_written_in_one_instant_still_have_an_order() {
        // A tie in mtime is broken by tag, so the list is total and a rollback's default target is not a coin toss.
        let tree = Tree::new("ties");
        tree.write("beta", 5_000);
        tree.write("alpha", 5_000);
        assert_eq!(
            tree.release().history(),
            vec!["alpha".to_string(), "beta".to_string()]
        );
    }

    #[test]
    fn a_link_target_that_is_not_one_of_this_trees_releases_has_no_tag() {
        let release = Release::at("/opt/holosmith");
        assert_eq!(
            release.tag_of(Path::new("releases/v0.1.0")),
            Some("v0.1.0".to_string())
        );
        assert_eq!(
            release.tag_of(Path::new("/opt/holosmith/releases/v0.1.0")),
            Some("v0.1.0".to_string())
        );
        for other in [
            Path::new("/usr/local/bin/holosmith"),
            Path::new("releases"),
            Path::new("releases/"),
            Path::new("somewhere/v0.1.0"),
            Path::new("/opt/elsewhere/releases/v0.1.0"),
        ] {
            assert_eq!(release.tag_of(other), None, "{}", other.display());
        }
    }

    #[test]
    fn the_running_file_names_the_release_directory_it_is_in() {
        // The shape a machine's release has: `<tree>/releases/<tag>/holosmith`.
        assert_eq!(
            running_tag(Path::new("/opt/holosmith/releases/v0.1.0/holosmith")),
            Some("v0.1.0".to_string())
        );
        assert_eq!(
            running_tag(Path::new(
                "target/install/opt/holosmith/releases/f2b3886-dirty/holosmith"
            )),
            Some("f2b3886-dirty".to_string()),
            "the rule is about the path's shape, so an install tree's release is a release"
        );
        for other in [
            // The development build, and a build script's artifact: not in a release directory.
            Path::new("target/x86_64-unknown-linux-musl/debug/holosmith"),
            Path::new("dist/x86_64-unknown-linux-musl/holosmith"),
            // A release directory's digest file, a file in the wrong tree, and a tag no directory may be named.
            Path::new("/opt/holosmith/releases/v0.1.0/holosmith.sha256"),
            Path::new("/opt/holosmith/v0.1.0/holosmith"),
            Path::new("/opt/holosmith/releases/a b/holosmith"),
            Path::new("holosmith"),
            Path::new("releases/v0.1.0"),
        ] {
            assert_eq!(running_tag(other), None, "{}", other.display());
        }
    }
}
