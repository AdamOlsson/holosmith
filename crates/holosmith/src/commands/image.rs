//! `holosmith image build` and `holosmith image run`: the two halves of one image, on their own.
//!
//! A project's image is a content address — `hs-<project>:<digest>` over the recipe's bytes and the base image's tag —
//! so "is it built?" is one existence check and the answer is free when it is ([`crate::imagebuild`]). `build` adds
//! *when*: a fresh machine's first session would otherwise pay a six-minute build before it answered anything, and an
//! operator who has just written a recipe wants to know it builds before a session depends on it. `build --product`
//! is the same verb for the two images this binary itself belongs in — `holosmith-proxy:<version>` and
//! `holosmith-base:<version>` — through the read and the build an install and a promotion share, so a script can make
//! a machine's images without running a whole deploy.
//!
//! `run` adds *where else it runs*: a project that wants to check in its own CI that its image works would otherwise
//! have to reproduce a session's container by hand, and the one flag that gets copied wrong is `--user` — root passes,
//! the image's own user passes, and the invoking uid, the one a session actually uses, may have no passwd entry inside
//! the image. Its shape comes from [`crate::container::SessionShape`], the same value a session's `docker run` takes
//! its lifecycle, hardening, limits and identity from, so the two cannot drift.
//!
//! stdout is the answer and stderr is progress (ADR-0092), in both verbs. `build`'s answer is `built hs-foo:…` or why
//! nothing was built; `run`'s answer is the command's own stdout, so the `docker run` line it used goes to stderr
//! beside the build's progress. A failed build exits 1 with the sentence on stderr — the tail of what the daemon said,
//! and the path of the whole log — except a build whose pinned fetch did not answer, which exits 4: that one is a host
//! that could not reach a pinned source — the musl cross toolchain at `musl.cc`, or the base recipe's pi install at npm's
//! registry — rather than a recipe that will not build, and the code is what a deploy's image step and
//! `scripts/verify.sh`'s `UNREACHABLE` already answer (ADR-0111). Every other refusal is exit 2 and one
//! sentence — the code every verb uses for "this cannot run here" — and `run` exits with its command's own status.

use std::path::PathBuf;
use std::process::ExitCode;

use crate::cli::ImageAction;
use crate::config::{Config, LoadError};
use crate::container::{ContainerSettings, ImageRun, SessionShape};
use crate::imagebuild::{self, Currency};
use crate::images::{self, BuildError, Images, Kind};
use crate::progress::Progress;
use crate::worktree;

pub fn run(action: ImageAction, named: Option<PathBuf>) -> ExitCode {
    let config = match Config::load(named) {
        Ok(loaded) => loaded.config,
        Err(LoadError::Invalid(problems)) => {
            eprint!("{problems}");
            return ExitCode::FAILURE;
        }
        Err(error) => {
            eprintln!("holosmith: image: {error}");
            return ExitCode::FAILURE;
        }
    };
    let settings = ContainerSettings::of(&config);
    match action {
        ImageAction::Build {
            project,
            base,
            product,
            force,
        } => {
            if product {
                // The pair a deploy's images phase builds — an install's, a repair's that skipped it, an upgrade's
                // before the drain — in the same order and by the same two functions: the read is the labels, and a
                // tag whose labels already name this binary is not rebuilt.
                return build_product(&settings.docker(), force);
            }
            build(&settings, project.as_deref(), base, force)
        }
        ImageAction::Run {
            project,
            work,
            command,
        } => run_in_image(&config, &settings, &project, work, command),
    }
}

/// One `image build --product`: the two images this binary's own bytes belong in.
///
/// **The read and the build are `scripts/deploy.sh`'s images phase's own two functions** — [`images::outstanding`]
/// says which of the pair is not this binary's and why, and [`images::ensure`] builds them proxy first. The phase and
/// this verb answer the same sentence for the same reason, so a machine prepared by this verb is prepared by exactly
/// what a deploy would have done, and the two cannot drift from each other.
///
/// `force` is the third thing this verb can ask for, and it is the one thing `outstanding` cannot express: a tag whose
/// labels already name this binary is current by definition, so a forced build names both kinds itself and passes
/// `no_cache` — the flag a `--force`d build's caller asked for, and the only sense in which re-running a build the
/// labels call current is not wasted minutes over a warm cache.
fn build_product(machine: &dyn Images, force: bool) -> ExitCode {
    let release = crate::version::VersionInfo::current();
    let digest = match images::own_digest() {
        Ok(digest) => digest,
        Err(sentence) => return failure("build", &sentence),
    };
    let pending = if force {
        [Kind::Proxy, Kind::Base]
            .into_iter()
            .map(|kind| (kind, "--force".to_string()))
            .collect::<Vec<(Kind, String)>>()
    } else {
        images::outstanding(machine, &release, &digest)
    };
    // The build's context is an archive holding the recipe and this program, so it is this process's own bytes that
    // go inside the images — the same read `deploy` step 3 makes before it compares any label.
    let binary = match std::env::current_exe() {
        Ok(binary) => binary,
        Err(error) => {
            return failure(
                "build",
                &format!(
                    "no image was built: this process's own path could not be read ({error}), and the build's \
                     context is an archive holding the Dockerfile and this program"
                ),
            );
        }
    };
    let mut progress = Line { verb: "build" };
    match images::ensure(
        machine,
        &binary,
        &digest,
        &release,
        &pending,
        "product",
        None,
        force,
        &mut progress,
    ) {
        Ok(sentence) => {
            println!("{sentence}");
            ExitCode::SUCCESS
        }
        Err(error) => build_failed("build", &error),
    }
}

/// One `image build`: the base, or a project's own image, as `force` asks.
fn build(settings: &ContainerSettings, project: Option<&str>, base: bool, force: bool) -> ExitCode {
    let currency = if force {
        Currency::Forced
    } else {
        Currency::Missing
    };
    let mut progress = Line { verb: "build" };
    let docker = settings.docker();
    let answer = if base {
        imagebuild::ensure_base(&docker, settings, currency, &mut progress)
    } else {
        let Some(project) = project else {
            // clap refuses this before the config is loaded; the arm is here because the enum allows it and a
            // `None` that panicked would be a panic in the one place a sentence belongs.
            return failure(
                "build",
                "no project was named: `holosmith image build <project>`, or `--base`",
            );
        };
        let root = match project_root(settings, project) {
            Ok(root) => root,
            Err(sentence) => return failure("build", &sentence),
        };
        imagebuild::ensure(&docker, settings, project, &root, currency, &mut progress)
    };
    match answer {
        Ok(sentence) => {
            println!("{sentence}");
            ExitCode::SUCCESS
        }
        Err(error) => build_failed("build", &error),
    }
}

/// One `image run`: the project's image, one command in a session's shape, and the command's own exit status.
///
/// The refusals come in the order the questions get cheaper and more local, so a machine that cannot run anything
/// still answers the ones an author can fix: what to run, which project, its recipe, the work directory, and only
/// then the daemon. Nothing here writes a row, creates a network or touches an event log — it is one `docker run`,
/// and `imagebuild::ensure` is the same build under the same lock and log a create does rather than a second one.
fn run_in_image(
    config: &Config,
    settings: &ContainerSettings,
    project: &str,
    work: Option<PathBuf>,
    command: Vec<String>,
) -> ExitCode {
    if command.is_empty() {
        return refused(
            "run",
            "nothing was named to run: write the command after `--`, as in \
             `holosmith image run <project> -- npm ci`",
        );
    }
    // The sentences are `image build`'s, because they are the same facts about the same name: a name no create would
    // take, and a project that is not there.
    let root = match project_root(settings, project) {
        Ok(root) => root,
        Err(sentence) => return refused("run", &sentence),
    };
    // The create's own `Unusable` sentence (ADR-0123): `ensure` would read the recipe again and answer it, but a
    // recipe that cannot become an image is worth refusing before the daemon question rather than after it.
    let resolved = match crate::projectimage::resolve(&root, project, &settings.image) {
        Ok(resolved) => resolved,
        Err(problem) => return refused("run", &problem.sentence()),
    };
    let work = match work {
        Some(path) => match std::fs::canonicalize(&path) {
            Ok(seen) if seen.is_dir() => seen,
            _ => {
                return refused(
                    "run",
                    &format!(
                        "the work directory {} is not a directory this machine has: `docker run -v` creates a \
                         missing source as an empty root-owned directory instead of mounting it, so name one that \
                         exists and that the daemon can see",
                        path.display()
                    ),
                );
            }
        },
        // The project's own checkout, which is what a session's worktree is a branch of. It is the mount source, so
        // it has to be a path the daemon can see for ADR-0035's reason: a projects root on a tmpfs the daemon does
        // not share would give the command an empty `/work`.
        None => root.clone(),
    };
    let daemon = crate::preflight::daemon(config);
    if daemon.is_failure() {
        return refused("run", &daemon.sentence);
    }
    let docker = settings.docker();
    let mut progress = Line { verb: "run" };
    // The build's answer — `built hs-foo:…`, or why nothing was built — is not repeated: the progress sink already
    // said it, and this verb's stdout belongs to the command.
    if let Err(error) = imagebuild::ensure(
        &docker,
        settings,
        project,
        &root,
        Currency::Missing,
        &mut progress,
    ) {
        return build_failed("run", &error);
    }
    let run = ImageRun {
        image: resolved.image,
        work,
        command,
        shape: SessionShape::of(&settings.data_root, settings.limits),
    };
    let arguments = run.run_args();
    // The line is progress and not the answer, which is why it is stderr: a pipeline that captures the command's
    // stdout gets the command's stdout and nothing else.
    eprintln!("holosmith: image run: {}", docker.line(&arguments));
    match docker.command_line(&arguments).status() {
        Ok(status) => exit_of(status),
        Err(error) => refused(
            "run",
            &format!("the docker command could not be run ({error})"),
        ),
    }
}

/// The project's checkout, or the sentence saying why `project` is not one of this machine's projects.
///
/// **The name is checked before it is joined, because what this answers becomes a directory** — and one caller mounts
/// it **writable** at [`crate::container::WORKDIR`]. `worktree::repository_of`'s own doc says it is the naming rule
/// and not the guard, and `projectimage::resolve` asks the name rule only when a recipe exists — so `..`, which no
/// create would accept, would resolve `<projects_root>/..` (the machine's whole root) and find no recipe to refuse it.
/// The rule is the create's ([`crate::projects::name_is_valid`]) asked here, once for both verbs.
///
/// A valid name with no directory under the projects root is the second sentence: a name the operator mistyped, and it
/// names the directory that was looked in, because `resolve` would answer "no recipe" for a directory that is not
/// there — a different fact from the one worth telling them.
fn project_root(settings: &ContainerSettings, project: &str) -> Result<PathBuf, String> {
    if !crate::projects::name_is_valid(project) {
        return Err(format!(
            "`{project}` is not a project name any create would take: a name is one path segment of letters, \
             digits, `.`, `_` and `-`, at most {} characters, not `.` or `..`, and not `{}`, which is where the \
             sessions' worktrees live",
            crate::projects::MAX_NAME_CHARS,
            crate::worktree::WORKTREES
        ));
    }
    let root = worktree::repository_of(&settings.projects_root, project);
    if !root.is_dir() {
        return Err(format!(
            "the project `{project}` is not under {}: add it with `holosmith project add`, or name one that is",
            settings.projects_root.display()
        ));
    }
    Ok(root)
}

/// A command's own exit status as this process's: its code, or 128 plus the signal that killed it, which is what a
/// shell reports for the same ending.
fn exit_of(status: std::process::ExitStatus) -> ExitCode {
    use std::os::unix::process::ExitStatusExt as _;
    let code = status
        .code()
        .or_else(|| status.signal().map(|signal| 128 + signal));
    ExitCode::from(code.and_then(|code| u8::try_from(code).ok()).unwrap_or(1))
}

/// One build failure, for either verb: exit 1, or 4 when a pinned fetch did not answer (ADR-0111).
///
/// A build that failed is neither verb's refusal — nothing about the invocation was wrong — so it keeps `build`'s
/// two codes rather than becoming 2.
fn build_failed(verb: &str, error: &BuildError) -> ExitCode {
    if error.fetch.is_some() {
        // The tree was never judged: a pinned fetch that did not answer is the same fact `scripts/deploy.sh`'s
        // images phase forwards as 4, and a caller that read it as 1 would record a refusal nobody made (ADR-0111).
        eprintln!("holosmith: image {verb}: {}", error.sentence);
        return ExitCode::from(crate::images::FETCH_UNANSWERED);
    }
    failure(verb, &error.sentence)
}

/// One sentence on stderr and a failed exit, which is every failure a build leaves.
fn failure(verb: &str, sentence: &str) -> ExitCode {
    eprintln!("holosmith: image {verb}: {sentence}");
    ExitCode::FAILURE
}

/// One sentence on stderr and exit 2: a call this machine cannot carry out, as every other verb answers one.
fn refused(verb: &str, sentence: &str) -> ExitCode {
    eprintln!("holosmith: image {verb}: {sentence}");
    ExitCode::from(2)
}

/// These verbs' progress sink: one line per fact on stderr, flushed.
///
/// The label is dropped for [`crate::progress::Announce`]'s reason read backwards: that sink prefixes a deploy's step
/// number because its report has one, and these verbs' reports are the line on stdout. The verb word is kept, so a
/// line says which of the two runs it belongs to.
struct Line {
    verb: &'static str,
}

impl Progress for Line {
    fn note(&mut self, _label: &str, phrase: &str) {
        use std::io::Write as _;
        let mut stderr = std::io::stderr();
        let _ = writeln!(stderr, "holosmith: image {}: {phrase}", self.verb);
        let _ = stderr.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt as _;

    /// Both halves of the verb's answer, including the one no case can measure: the gate runs a command that exits 7,
    /// and a command a signal ended is a status no `sh -c` in the gate produces.
    #[test]
    fn a_status_is_its_code_or_128_plus_the_signal_that_ended_it() {
        // `from_raw` takes a wait status: the code is the high byte, the signal the low seven bits, so `9` is SIGKILL
        // and `7 << 8` is exit 7 — a shell reports that one as `killed` and 137.
        assert_eq!(
            exit_of(std::process::ExitStatus::from_raw(9)),
            ExitCode::from(137)
        );
        assert_eq!(
            exit_of(std::process::ExitStatus::from_raw(7 << 8)),
            ExitCode::from(7)
        );
    }
}

#[cfg(test)]
mod products {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::path::Path;

    use super::*;
    use crate::images::{
        Expectation, Input, LABEL_BINARY, LABEL_GIT_TAG, LABEL_PI, LABEL_VERSION, Log,
    };
    use crate::version::VersionInfo;

    /// The daemon `image build --product` asks, as the two answers the verb reads: which tags already carry this
    /// binary's labels, and what it was asked to build.
    ///
    /// [`Images`] is the seam production's `Docker` is behind, so both arms of the verb — a pair to build and a pair
    /// that is already there — are measured with no socket and no minutes of `docker build`.
    struct Products {
        /// The tags the daemon already holds with **this binary's** labels: the state a second run finds.
        current: Vec<String>,
        built: RefCell<Vec<String>>,
    }

    impl Products {
        fn new(current: Vec<String>) -> Self {
            Self {
                current,
                built: RefCell::default(),
            }
        }

        fn built(&self) -> Vec<String> {
            self.built.borrow().clone()
        }
    }

    /// The four labels an image carries when it is this binary's, which is the whole of what the read compares.
    fn this_binarys_labels() -> BTreeMap<String, String> {
        let release = VersionInfo::current();
        let digest = images::own_digest().expect("this process's own bytes are readable");
        BTreeMap::from([
            (LABEL_VERSION.to_string(), release.version),
            (LABEL_GIT_TAG.to_string(), release.git_tag),
            (LABEL_PI.to_string(), release.pi_version),
            (LABEL_BINARY.to_string(), digest),
        ])
    }

    impl Images for Products {
        fn daemon_arch(&self) -> Result<String, String> {
            // This machine's own word, so the architecture guard passes: every arm here is about which images the
            // verb builds, not about a daemon that builds for something else.
            let arch = env!("HOLOSMITH_TARGET")
                .split('-')
                .next()
                .unwrap_or_default();
            Ok(match arch {
                "x86_64" => "amd64".to_string(),
                "aarch64" => "arm64".to_string(),
                other => other.to_string(),
            })
        }

        fn labels(&self, image: &str) -> Result<Option<BTreeMap<String, String>>, String> {
            Ok(self
                .current
                .iter()
                .any(|tag| tag == image)
                .then(this_binarys_labels))
        }

        fn build(
            &self,
            tag: &str,
            _input: Input<'_>,
            _args: &[String],
            _log: Option<&Path>,
        ) -> Result<Log, String> {
            self.built.borrow_mut().push(tag.to_string());
            Ok(Log {
                success: true,
                text: String::new(),
            })
        }
    }

    /// The pair an install builds, in the order it builds it: the proxy first, because that is what its proxies
    /// start from, and then the base. Nothing named `--base` or a project's image is touched.
    #[test]
    fn a_machine_with_neither_image_builds_the_proxy_then_the_base() {
        let machine = Products::new(Vec::new());
        assert_eq!(build_product(&machine, false), ExitCode::SUCCESS);
        assert_eq!(
            machine.built(),
            [
                Kind::Proxy.image(),
                Kind::Base.image(),
                // ... and the tags are the release's own, so the read and the build name one image.
            ]
        );
        assert_eq!(
            machine.built(),
            [images::proxy_image(), images::base_image()]
        );
    }

    /// The second run, which is what makes the verb idempotent: a pair whose labels name this binary is current, so
    /// nothing is built and the answer says so.
    #[test]
    fn a_pair_that_already_carries_this_binarys_labels_builds_nothing() {
        let machine = Products::new(vec![images::proxy_image(), images::base_image()]);
        assert_eq!(build_product(&machine, false), ExitCode::SUCCESS);
        assert_eq!(machine.built(), Vec::<String>::new());
        // And the read is the one two other verbs make: the same tag, the same four labels, the same verdict.
        let release = VersionInfo::current();
        let digest = images::own_digest().expect("this process's own bytes are readable");
        for kind in [Kind::Proxy, Kind::Base] {
            assert_eq!(
                images::read(&machine, &Expectation::of_release(kind, &release, &digest)),
                images::Status::Current,
                "{kind:?} is not read as current"
            );
        }
    }

    /// A build whose **pinned fetch did not answer** keeps `deploy`'s exit 4 rather than `build`'s 1: that one is a
    /// host that could not reach a pinned source, not a recipe that will not build, and a caller that read it
    /// as 1 would record a refusal nobody made (ADR-0111). The classification is [`images::BuildError`]'s and the code
    /// is this verb's shared with `image build`, so one test pins the pair together.
    #[test]
    fn a_build_whose_pinned_fetch_did_not_answer_answers_four() {
        struct Unreachable;
        impl Images for Unreachable {
            fn daemon_arch(&self) -> Result<String, String> {
                Ok("amd64".to_string())
            }
            fn labels(&self, _image: &str) -> Result<Option<BTreeMap<String, String>>, String> {
                Ok(None)
            }
            fn build(
                &self,
                _tag: &str,
                _input: Input<'_>,
                _args: &[String],
                _log: Option<&Path>,
            ) -> Result<Log, String> {
                // The three facts a fetch that did not answer leaves: the host's name, the instruction the build
                // stopped at, and BuildKit's last line naming curl's status (28 is its timeout). The classification
                // reads all three — the host and the instruction are what tie the log to *this* download (ADR-0167).
                Ok(Log {
                    success: false,
                    text: "#4 [2/6] RUN curl -fsSL https://musl.cc/x86_64-linux-musl-cross.tgz\n\
                           #4 ERROR: process \"/bin/sh -c curl -fsSL https://musl.cc/x86_64-linux-musl-cross.tgz\" did \
                           not complete successfully: exit code: 28\n\
                           --------\n\
                            > [2/6] RUN curl -fsSL https://musl.cc/x86_64-linux-musl-cross.tgz:\n\
                           0.512 curl: (28) Connection timed out after 300000 milliseconds\n\
                           --------\n\
                           ERROR: failed to build: failed to solve: process \"/bin/sh -c curl -fsSL \
                           https://musl.cc/x86_64-linux-musl-cross.tgz\" did not complete successfully: exit code: 28"
                        .to_string(),
                })
            }
        }
        assert_eq!(
            build_product(&Unreachable, false),
            ExitCode::from(crate::images::FETCH_UNANSWERED)
        );
    }

    /// `--force` is the one thing the read cannot say: a tag the labels call current is rebuilt, and both of them
    /// are, because a caller that asked to rebuild the images asked about the pair.
    #[test]
    fn a_forced_build_rebuilds_both_images_the_labels_call_current() {
        let machine = Products::new(vec![images::proxy_image(), images::base_image()]);
        assert_eq!(build_product(&machine, true), ExitCode::SUCCESS);
        assert_eq!(
            machine.built(),
            [images::proxy_image(), images::base_image()]
        );
    }
}
