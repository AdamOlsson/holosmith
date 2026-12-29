//! The session base image, from the Dockerfile embedded here.
//!
//! The Dockerfile is `include_str!`ed rather than shipped beside the binary: a build runs on a machine that
//! has the artifact and nothing else, so the recipe has to be *inside* it. The body is in `images/`, because a
//! Dockerfile written as a Rust string literal is a file no linter reads and no human diffs.
//!
//! **A project's own image is not this one and is not built here.** `crate::projects::projectimage` resolves a project's
//! `docker/Dockerfile` into `hs-<project>:<digest>` and `crate::projects::imagebuild` builds it, from the project root as the
//! context — which is why that recipe is a file in the project's tree and not a string in this binary (ADR-0126).
//! This module is the one session recipe Holosmith itself owns.
//!
//! Three things about a build are load-bearing and each has its own doc comment below:
//!
//! - **The daemon is handed a tar on stdin**, not a directory: `docker build -` reads a context from an
//!   archive, which is the only way to build without a directory on disk that holds a copy of this binary. What
//!   travels in it besides the Dockerfile and the binary is [`Context`]'s answer, which is nothing for this
//!   recipe: it installs no Rust build for a context to reach.
//! - **The image's labels are the read.** a second build must build nothing, and the
//!   five `org.holosmith.*` labels are what says an image was built by *this* binary — not a tag, which any
//!   `docker tag` can move, and not a build timestamp, which says nothing about what is inside. One of them is a
//!   digest of the bytes the build copies, because `git describe --dirty` names the same tree twice and the
//!   acceptance's word is *the binary*.
//! - **The architecture is checked once, before the first build.** A daemon on another machine (a
//!   `docker_host` pointing at a socket elsewhere) builds images for *its* architecture, and an image whose
//!   base is `arm64` cannot run the `x86_64` binary the archive put in it.
//!
//! [`Images`] is the seam: four daemon questions are what a build asks, and a test drives the whole
//! read-and-build path through a fake without a daemon.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use std::time::Duration;

use crate::docker::Docker as DockerPort;
use crate::docker::cli::Docker;
use crate::progress::Progress;

pub mod companion_image;
pub mod imagebuild;
pub mod machine_cache;
pub mod project_image;

/// The facts an image build labels an image with, from whichever release is being built for.
pub trait Release {
    fn version(&self) -> &str;
    fn git_tag(&self) -> &str;
    fn pi_version(&self) -> &str;
}

/// This build's own release facts, for the paths that build for the running binary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentRelease {
    pub version: String,
    pub git_tag: String,
    pub pi_version: String,
}

impl CurrentRelease {
    pub fn current() -> Self {
        Self {
            version: holosmith_core::VERSION.to_string(),
            git_tag: env!("HOLOSMITH_GIT_TAG").to_string(),
            pi_version: holosmith_core::pins::pi_version().to_string(),
        }
    }
}

impl Release for CurrentRelease {
    fn version(&self) -> &str {
        &self.version
    }
    fn git_tag(&self) -> &str {
        &self.git_tag
    }
    fn pi_version(&self) -> &str {
        &self.pi_version
    }
}

/// The exit code a build answers when a **pinned fetch did not answer** — the musl cross toolchain unreachable at
/// `musl.cc`, or the base recipe's pi install unreachable at npm's registry, while an image is built — rather than a
/// recipe that will not build.
///
/// `4`, because 0, 1, 2 and 3 are spoken for: 1 is a build that failed, 2 is a gate invoked wrongly, and 3 is
/// `scripts/check-crate-set.sh`'s stale image. The code exists so that a caller can tell an outage from a verdict:
/// `scripts/verify.sh` prints a line that measured nothing and exits the same 4 rather than a `FAIL` (ADR-0111).
pub const FETCH_UNANSWERED: u8 = 4;

/// The **generic** session image's Dockerfile: pi at the pinned version, node under it, git, CA certificates,
/// `openssl` and `procps`, and nothing else.
///
/// This repository's own toolchain lives in `docker/Dockerfile` at the project root instead: the two answer
/// different projects rather than different moments of one, and a project that needs a package builds its own
/// image `FROM` this one (`crate::projects::projectimage`). It carries no binary at all; the `Context` it is
/// handed is empty.
pub const BASE_DOCKERFILE: &str = include_str!("../../images/base.Dockerfile");

/// The entries a build context carries, each written under the path it is named by, with the text the daemon reads
/// there.
///
/// The path is the file's real relative path in this repository, so a context's names are the tree's names and a
/// slice of these is a list of files rather than of labels for them. The recipe this module builds is handed an
/// empty one: a project's recipe is the one with files to reach, and it is built from a directory rather than from an
/// archive ([`crate::projects::projectimage::Build`]).
pub type Context = [(&'static str, &'static str)];

/// The build argument a recipe with a rust stage reads its base's reference from. Its value is
/// [`holosmith_core::pins::rust_image`]'s, so a recipe holds no digest and a bump is one edit (ADR-0118). It is a **project's**
/// argument: the recipe that declares it is `docker/Dockerfile`, handed it by
/// [`crate::projects::projectimage::Build::arguments`]. The base recipe declares no such argument; the one argument a
/// **base** build carries that no label writes is [`SUBAGENTS_ARG`].
pub const RUST_IMAGE_ARG: &str = "HOLOSMITH_RUST_IMAGE";

/// The pi version, as the base recipe's install step reads it and as an [`Expectation`] sends it.
///
/// One constant because two places spell it — the recipe's `ARG` line and the `--build-arg` pair — and a third spelling
/// is a build handed an argument no instruction reads, or an instruction reading one nothing sent. Its value is
/// [`holosmith_core::pins::pi_version`]'s, so `compose.yaml's x-build-args` stays the one copy of the version itself.
pub const PI_ARG: &str = "HOLOSMITH_PI_VERSION";

/// The pinned node base's reference, as the session base recipe's `FROM` reads it.
pub const NODE_IMAGE_ARG: &str = "HOLOSMITH_NODE_IMAGE";

/// The delegation extension's version, as the base recipe's install step reads it.
///
/// It is the one argument a base build carries that no `LABEL` writes and the skip rule never reads: the extension
/// changes what the image **holds**, so its value belongs above the `RUN` that spends it rather than at the bottom
/// beside the labels (ADR-0115). A version is not a fact this binary knows about itself — nothing in `version --json`
/// or `doctor` reports it — so there is no label key for it, and an image whose extension is another version is
/// current until its recipe changes, which is what the recipe's bytes going into `HOLOSMITH_BINARY_SHA256` measures.
pub const SUBAGENTS_ARG: &str = "HOLOSMITH_SUBAGENTS_VERSION";

/// The pinned Debian `fd-find` package version the base recipe's apt step reads.
pub const FD_FIND_ARG: &str = "HOLOSMITH_FD_FIND_VERSION";

/// The pinned Debian `ripgrep` package version the base recipe's apt step reads.
pub const RIPGREP_ARG: &str = "HOLOSMITH_RIPGREP_VERSION";

/// The labels an image carries: the four facts this binary knows about itself, all under this build's own namespace.
///
/// Read back by the images phase's skip rule and by `doctor`, so the spelling is a contract: an image built by another
/// tool and labelled differently is "not built from this binary's Dockerfile" rather than "close enough".
///
/// There is no label for the recipe's package set. The set is fixed — this repository's own toolchain, the crate set
/// and the npm cache are a project's recipe's, and pi and git are the base's — so there is no list a machine could
/// change and nothing for a label to carry, and an image built by a release that still wrote
/// `org.holosmith.toolchains` is not current because the recipe it was built from is not this one.
pub const LABEL_VERSION: &str = "org.holosmith.version";
pub const LABEL_GIT_TAG: &str = "org.holosmith.git-tag";
pub const LABEL_PI: &str = "org.holosmith.pi-version";
/// The SHA-256 of the binary bytes the image was built from — the label that makes the skip rule see a
/// **rebuilt** artifact.
///
/// The git tag alone cannot answer that question. `HOLOSMITH_GIT_TAG` is `git describe --tags --always --dirty`
/// (`build.rs`), so two builds of the same commit — or of the same *dirty tree*, which is what a working tree
/// gets — carry the same tag while their bytes differ: edit a file, rebuild, and a label set of
/// version + tag + pi reads as current over an image holding the previous binary, while a running container keeps
/// using it. The acceptance's word is "the binary", so the read measures the binary.
pub const LABEL_BINARY: &str = "org.holosmith.binary-sha256";

/// The **base** image's build bound: its first build installs pi over the network.
///
/// Forty minutes, because the base image's `npm install` fetches pi from a package manager and its `apt-get` installs
/// a set of packages, and because the base it builds `FROM` may have to be pulled first. **Measured at 10 min 30 s
/// with the base image already on the machine** — `node` is 333 MB, so a cold one also pulls that, which this bound
/// has to cover. It is a **bound** and not a timeout to fail by: `Ok(None)` from the build is "the build did not
/// finish", which stops the step with a sentence rather than hanging a build nobody is watching.
pub const BUILD_TIMEOUT: Duration = Duration::from_secs(2400);

/// One **project's** build bound: an hour, because a project's first build is slower than the base image's above.
///
/// A project's recipe installs its own toolchain — this repository's installs a Rust toolchain, runs `cargo vendor`
/// over the lock and `npm ci` over the web app — and none of it is measured here: the number is the base image's
/// [`BUILD_TIMEOUT`] with room on top, because the one build this repository can time is not the build a project's
/// author wrote. It is a **bound** and not a timeout to fail by, for the same reason: a build that does not finish
/// inside it is `Ok(None)` from [`Docker::build_bounded`], which is a sentence rather than a wedged session.
pub const PROJECT_BUILD_TIMEOUT: Duration = Duration::from_secs(3600);

/// `holosmith-base:<version>`: the generic session image, which a project that is not this repository runs in.
pub fn base_image() -> String {
    holosmith_core::version::base_image()
}

/// Which image a build names: the one session base image.
///
/// There is no other arm. This repository's own session image is a **project's** image — `hs-holosmith:<digest>` over
/// `docker/Dockerfile` — so it is resolved and built by [`crate::projects::projectimage`] and [`crate::projects::imagebuild`] like any
/// other project's, and a build that stamped labels on it would claim to have read a recipe it did not (ADR-0126).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Base,
}

impl Kind {
    /// The Dockerfile the daemon is handed, out of the archive it reads.
    pub fn dockerfile(self) -> &'static str {
        match self {
            Self::Base => BASE_DOCKERFILE,
        }
    }

    /// The name this binary builds and tags it by.
    pub fn image(self) -> String {
        self.image_of(holosmith_core::VERSION)
    }

    /// The same name for **another version**.
    ///
    /// One format string per kind, so the tag a build creates and the tag a binary asks for at its next boot are the
    /// same string: each composes it from its own version.
    pub fn image_of(self, version: &str) -> String {
        match self {
            Self::Base => holosmith_core::version::base_image_of(version),
        }
    }

    /// The label keys this image carries: the four facts every image has.
    ///
    /// A list rather than four constants compared by hand, so that "which labels does this image have" is one
    /// answer that [`Expectation::mismatches`] and the tests both read.
    pub fn tags(self) -> &'static [&'static str] {
        &[LABEL_VERSION, LABEL_GIT_TAG, LABEL_PI, LABEL_BINARY]
    }
}

/// What one image's labels must say, from a release's own values.
///
/// Built from a [`VersionInfo`] — which is *this* process's values — and from a **digest of the binary the build is
/// made from**: an image is current when its labels are exactly this,
/// which is why nothing here reads a build timestamp or an image id — a rebuild of identical inputs would change
/// both and still be current. The binary is in the list because it is the one input a tag cannot describe: two
/// builds of the same commit (or of the same dirty tree) carry the same `git describe`, and an image built from the
/// older one would otherwise read as current.
///
/// Every image carries the digest, including the base image, whose recipe copies no binary at all: the label is the
/// **build's** fact — these bytes went into this recipe — and a rule that skipped it there would leave the image the
/// previous artifact built reading as current.
///
/// The `kind` is a field because the **tag** the image is read and built under is `kind`'s, and that depends on the
/// version: a build for 0.2.0 asks the daemon for `holosmith-base:0.2.0`, not `holosmith-base:0.1.0`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expectation {
    pub kind: Kind,
    pub version: String,
    pub git_tag: String,
    pub pi_version: String,
    /// Lowercase hex SHA-256 of the program the build's archive hands the daemon.
    pub binary: String,
}

impl Expectation {
    /// This **running binary's** values for `kind`.
    ///
    /// It reads `binary`, because the digest is a property of those bytes and nothing else: a `Expectation`
    /// without one would be a skip rule blind to the very thing the acceptance names, so the constructor cannot
    /// produce it.
    pub fn of(kind: Kind, binary: &Path) -> Result<Self, String> {
        Ok(Self::of_digest(kind, &digest(binary)?))
    }

    /// The same expectation from a digest the caller already computed.
    ///
    /// This is what `doctor` uses, through [`own_digest`]: the value is *this process's* bytes, it cannot change
    /// while the process runs, and hashing a multi-megabyte artifact once per build is work nobody asked for.
    /// Nothing can invent a digest this way that is not a file's: the only producer of the argument in the product
    /// is [`own_digest`], and the tests take theirs from the same function or from [`digest`] over the artifact they
    /// build.
    pub fn of_digest(kind: Kind, binary: &str) -> Self {
        Self::of_release(kind, &CurrentRelease::current(), binary)
    }

    /// The expectation for **another version**: a build for a binary other than the running one.
    ///
    /// Every `env!` value [`of_digest`](Self::of_digest) reads is a fact of the *building* binary, so a caller
    /// building images another binary will run states its version, git tag and pinned pi here instead.
    pub fn of_release(kind: Kind, release: &dyn Release, binary: &str) -> Self {
        Self {
            kind,
            version: release.version().to_string(),
            git_tag: release.git_tag().to_string(),
            pi_version: release.pi_version().to_string(),
            binary: binary.to_string(),
        }
    }

    /// The tag this image is read and built under: `holosmith-base:<version>`.
    pub fn tag(&self) -> String {
        self.kind.image_of(&self.version)
    }

    /// The label keys this image is expected to carry.
    fn keys(&self) -> &'static [&'static str] {
        self.kind.tags()
    }

    /// What one label must hold, or `None` for a key this image does not carry.
    fn value(&self, key: &str) -> Option<String> {
        match key {
            LABEL_VERSION => Some(self.version.clone()),
            LABEL_GIT_TAG => Some(self.git_tag.clone()),
            LABEL_PI => Some(self.pi_version.clone()),
            LABEL_BINARY => Some(self.binary.clone()),
            _ => None,
        }
    }

    /// One sentence per key that is absent or different; empty means the labels are this binary's.
    ///
    /// The sentence names the label by its last word (`pi-version`, not `org.holosmith.pi-version`) and carries
    /// both values, because the operator's question is "what did I build against" and the fix is a rebuild.
    pub fn mismatches(&self, labels: &BTreeMap<String, String>) -> Vec<String> {
        let mut sentences = Vec::new();
        for key in self.keys() {
            let Some(wanted) = self.value(key) else {
                continue;
            };
            match labels.get(*key) {
                Some(found) if *found == wanted => {}
                Some(found) => sentences.push(format!(
                    "its {} label says {found}, and this binary's is {wanted}",
                    label_word(key)
                )),
                None => sentences.push(format!(
                    "its {} label is absent, and this binary's is {wanted}",
                    label_word(key)
                )),
            }
        }
        sentences
    }

    /// Whether **none** of this image's keys is present, which is "built by something other than this binary's
    /// Dockerfile" (or by a release old enough to have written no labels).
    ///
    /// Docker answers a **nil map** for an image that carries no labels at all — `null` from
    /// `{{json .Config.Labels}}`, which [`parse_labels`] turns into an empty map — so "no labels" and "someone
    /// else's labels and none of ours" arrive here as the same answer, and both mean the same thing: there is
    /// nothing to compare, rather than something that compared unequal. That distinction is the whole reason this
    /// is a predicate instead of an `is_empty()`: an image carrying one of the keys with a different value is
    /// *not* unbuilt, and must be reported key by key.
    pub fn unbuilt(&self, labels: &BTreeMap<String, String>) -> bool {
        self.keys().iter().all(|key| !labels.contains_key(*key))
    }

    /// `(key, value)` pairs as the Dockerfile receives them: `--build-arg KEY=value`, once per pair.
    ///
    /// Four of them are the labels' and nothing else: every one of those values is written by a `LABEL` line and read
    /// back by the skip rule, and one spelling on both sides is what makes the read and the build agree. The others
    /// are the base recipe's spent inputs: [`SUBAGENTS_ARG`]'s delegation version, [`FD_FIND_ARG`]'s and
    /// [`RIPGREP_ARG`]'s package versions, and [`NODE_IMAGE_ARG`]'s base reference, all read from the compose.yaml
    /// x-build-args pins rather than carried in an [`Expectation`] field.
    pub fn build_args(&self) -> Vec<(String, String)> {
        vec![
            ("HOLOSMITH_VERSION".to_string(), self.version.clone()),
            ("HOLOSMITH_GIT_TAG".to_string(), self.git_tag.clone()),
            (PI_ARG.to_string(), self.pi_version.clone()),
            (
                SUBAGENTS_ARG.to_string(),
                holosmith_core::pins::subagents_version().to_string(),
            ),
            (
                FD_FIND_ARG.to_string(),
                holosmith_core::pins::fd_find_version().to_string(),
            ),
            (
                RIPGREP_ARG.to_string(),
                holosmith_core::pins::ripgrep_version().to_string(),
            ),
            ("HOLOSMITH_BINARY_SHA256".to_string(), self.binary.clone()),
            (
                NODE_IMAGE_ARG.to_string(),
                holosmith_core::pins::node_image().to_string(),
            ),
        ]
    }
}

/// The last word of a label key, which is what its sentence calls it.
fn label_word(key: &str) -> &'static str {
    match key {
        LABEL_VERSION => "version",
        LABEL_GIT_TAG => "git-tag",
        LABEL_PI => "pi-version",
        LABEL_BINARY => "binary-sha256",
        _ => "label",
    }
}

/// The SHA-256 of a file, lowercase hex: what `org.holosmith.binary-sha256` carries.
///
/// Written here rather than taken from a crate: this build's dependencies are fixed (`--locked`), the only
/// question asked of it is "are these the same bytes", and forty lines checked against the standard's own test
/// vectors are easier to trust than a dependency nothing else needs. It is **not** a security boundary — the
/// producer and the consumer of the label are the same program — but it is the real algorithm, so an operator
/// can compare it with `sha256sum` on the artifact and see why a build wants to rebuild.
pub fn digest(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|error| {
        format!(
            "the binary at {} could not be read for its digest ({error}): an image's labels name the bytes it was \
             built from, and a read that cannot measure them cannot say whether an image is current",
            path.display()
        )
    })?;
    Ok(hex(&sha256(&bytes)))
}

/// The SHA-256 of **this process's own binary**, hashed once per process.
///
/// Which binary a build uses and which one an image's label must match are the same question — this
/// one — so it is asked once. A failed read is cached too: a process whose own path cannot be read will not
/// grow one, and a second failure costs the same sentence.
pub fn own_digest() -> Result<String, String> {
    static DIGEST: std::sync::OnceLock<Result<String, String>> = std::sync::OnceLock::new();
    DIGEST
        .get_or_init(|| {
            let path = std::env::current_exe().map_err(|error| {
                format!(
                    "this process's own path could not be read ({error}): an image's labels name the bytes it \
                     was built from, so nothing can say whether an image is current without them"
                )
            })?;
            digest(&path)
        })
        .clone()
}

/// Lowercase hex, shared with the core library's hashing.
///
/// `pub(crate)`, so `remote`'s digest of the file it sends is written by the same two functions [`digest`] and
/// [`own_digest`] use rather than by a third hex writer beside them.
pub(crate) use holosmith_core::hash::{hex, sha256};

/// What one `docker build` is handed as its context.
///
/// Two shapes because the two things this tree builds are two different things: the base image is an archive
/// on stdin — the Dockerfile and the binary, embedded in this binary, with no directory on disk that holds a copy of
/// either — and a project's image is a directory on disk, `<project root>`, which Docker filters by the project's own
/// `.dockerignore` and reads `docker/Dockerfile` from (ADR-0123, ADR-0126).
///
/// The shape decides three things at once, which is why it is one value: whether the child's stdin is a pipe or
/// `/dev/null`, how long the build may take ([`BUILD_TIMEOUT`] or [`PROJECT_BUILD_TIMEOUT`]), and what a build that
/// never finished is told it was building.
#[derive(Debug, Clone, Copy)]
pub enum Input<'a> {
    /// A tar on stdin: `Dockerfile`, the binary, then [`Kind::context`]'s entries.
    Archive(&'a [u8]),
    /// A directory on disk, and the recipe inside it: Docker reads `Dockerfile` from the context's root and a
    /// project's recipe is at `<project root>/docker/Dockerfile`, so the recipe is `-f`'s argument (ADR-0123).
    Directory { recipe: &'a Path, context: &'a Path },
}

/// The child's answer: whether the build succeeded, and its combined output.
///
/// Both halves are needed: a failure's sentence is parsed out of the output, and a success prints nothing worth
/// reading but is still the step's evidence. It is one value rather than `Result<(), String>` because a failed
/// build is an *answer* — the daemon ran, decided, and said why — and only a daemon that could not be asked at
/// all is a `Result`'s `Err`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Log {
    pub success: bool,
    pub text: String,
}

/// The daemon questions an image build asks, and nothing else.
///
/// [`Docker`] is the production implementation and the only one; a fake exists for the tests that drive the images
/// phase
/// without a daemon (see the module docs).
pub trait Images {
    /// `docker version --format '{{.Server.Arch}}'` → `amd64`/`arm64` (Docker's words).
    fn daemon_arch(&self) -> Result<String, String>;

    /// Whether `image` is on this machine. A default answer reads its labels; adapters override it.
    fn image_exists(&self, image: &str) -> Result<bool, String> {
        Ok(self.labels(image)?.is_some())
    }

    /// The label map of `image`: `Ok(Some(map))` when it is there, `Ok(None)` when it is not, and
    /// `Ok(Some(empty))` for an image that carries no labels at all.
    fn labels(&self, image: &str) -> Result<Option<BTreeMap<String, String>>, String>;

    /// One `docker build` for `tag`, answering its combined output.
    ///
    /// `args` is the argument vector up to what the input itself contributes, `-t <tag>` included: an archive's is
    /// [`build_arguments`]' — the labels' `--build-arg`s and a trailing `-`, which is the context on stdin — and a
    /// directory's is [`build_head`]'s, with the path appended here, because a `Path` is not the `String` an argument
    /// vector holds.
    ///
    /// `log` is where the build's whole output is kept when somebody will read it: a caller with no log passes
    /// `None`, while a session's lazy build keeps `<data>/images/<repository>.log`, because the sentence that build
    /// puts on the row is a bounded tail.
    fn build(
        &self,
        tag: &str,
        input: Input<'_>,
        args: &[String],
        log: Option<&Path>,
    ) -> Result<Log, String>;
}

impl Images for Docker {
    fn daemon_arch(&self) -> Result<String, String> {
        Docker::run(self, &["version", "--format", "{{.Server.Arch}}"])
            .map(|arch| arch.trim().to_string())
            .map_err(|error| error.to_string())
    }

    fn image_exists(&self, image: &str) -> Result<bool, String> {
        Docker::image_exists(self, image).map_err(|error| error.to_string())
    }

    fn labels(&self, image: &str) -> Result<Option<BTreeMap<String, String>>, String> {
        // Existence first, so that "not there" is an answer and a daemon that cannot answer is not mistaken for
        // it: an image whose label read fails *after* the daemon said it exists is a machine problem, which is
        // an `Err` here and a sentence for the operator.
        if !Docker::image_exists(self, image).map_err(|error| error.to_string())? {
            return Ok(None);
        }
        Docker::image_inspect(self, image, "{{json .Config.Labels}}")
            .map(|text| Some(parse_labels(&text)))
            .map_err(|error| error.to_string())
    }

    fn build(
        &self,
        tag: &str,
        input: Input<'_>,
        args: &[String],
        log: Option<&Path>,
    ) -> Result<Log, String> {
        let bound = match input {
            Input::Archive(_) => BUILD_TIMEOUT,
            Input::Directory { .. } => PROJECT_BUILD_TIMEOUT,
        };
        let (stdin, arguments) = match input {
            Input::Archive(archive) => (Some(archive), args.to_vec()),
            Input::Directory { recipe, context } => {
                let mut arguments = args.to_vec();
                arguments.push("-f".to_string());
                arguments.push(recipe.to_string_lossy().into_owned());
                arguments.push(context.to_string_lossy().into_owned());
                (None, arguments)
            }
        };
        match Docker::build_bounded(self, &arguments, stdin, log, bound) {
            Ok(Some(log)) => Ok(log),
            // The two contexts do not fail the same way: the base image's first build installs pi and pi-subagents
            // from npm and runs apt-get over the network, and a project's builds whatever its author wrote. One
            // sentence each, so an operator reading the row is told about the build that was actually running.
            Ok(None) => Err(match input {
                Input::Archive(_) => format!(
                    "the build of {tag} did not finish within {}s and was killed: a first build installs pi and \
                     pi-subagents from npm and runs apt-get over the network, so this is a machine that could not \
                     reach it rather than a Dockerfile that is wrong{}",
                    bound.as_secs(),
                    log_clause(log)
                ),
                Input::Directory { .. } => format!(
                    "the build of {tag} did not finish within {}s and was killed: a project's first build installs \
                     the toolchain its recipe names and fetches whatever that recipe fetches, so this is a recipe \
                     that takes longer than one build may rather than a Dockerfile that is wrong{}",
                    bound.as_secs(),
                    log_clause(log)
                ),
            }),
            Err(error) => Err(format!("{error}{}", log_clause(log))),
        }
    }
}

/// The broker's Docker port seen as the images seam, so one image-build implementation serves both roles.
pub struct PortImages<'a>(pub &'a dyn DockerPort);

fn build_request_from_args(
    tag: &str,
    input: Input<'_>,
    args: &[String],
    log: Option<&Path>,
) -> Result<crate::docker::BuildImageRequest, String> {
    let no_cache = args.iter().any(|argument| argument == NO_CACHE);
    let force_rm = args.iter().any(|argument| argument == FORCE_RM);
    let mut build_args = Vec::new();
    let mut cache_from = Vec::new();
    let mut cache_to = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--build-arg" => {
                if let Some(pair) = args.get(index + 1)
                    && let Some((key, value)) = pair.split_once('=')
                {
                    build_args.push((key.to_string(), value.to_string()));
                    index += 2;
                    continue;
                }
            }
            "--cache-from" => {
                if let Some(value) = args.get(index + 1) {
                    cache_from.push(value.clone());
                    index += 2;
                    continue;
                }
            }
            "--cache-to" => {
                if let Some(value) = args.get(index + 1) {
                    cache_to = Some(value.clone());
                    index += 2;
                    continue;
                }
            }
            _ => {}
        }
        index += 1;
    }
    let (source, timeout) = match input {
        Input::Archive(bytes) => (
            crate::docker::BuildSource::Archive(bytes.to_vec()),
            BUILD_TIMEOUT,
        ),
        Input::Directory { recipe, context } => (
            crate::docker::BuildSource::Directory {
                recipe: recipe.to_path_buf(),
                context: context.to_path_buf(),
            },
            PROJECT_BUILD_TIMEOUT,
        ),
    };
    Ok(crate::docker::BuildImageRequest {
        tag: tag.to_string(),
        source,
        build_args,
        no_cache,
        force_rm,
        cache_from,
        cache_to,
        log: log.map(Path::to_path_buf),
        timeout,
    })
}

impl Images for PortImages<'_> {
    fn daemon_arch(&self) -> Result<String, String> {
        self.0.image_arch().map_err(|error| error.to_string())
    }

    fn image_exists(&self, image: &str) -> Result<bool, String> {
        self.0
            .image_exists(image)
            .map_err(|error| error.to_string())
    }

    fn labels(&self, image: &str) -> Result<Option<BTreeMap<String, String>>, String> {
        self.0
            .image_labels(image)
            .map_err(|error| error.to_string())
    }

    fn build(
        &self,
        tag: &str,
        input: Input<'_>,
        args: &[String],
        log: Option<&Path>,
    ) -> Result<Log, String> {
        let request = build_request_from_args(tag, input, args, log)?;
        let answer = self
            .0
            .build_image(&request)
            .map_err(|error| error.to_string())?;
        Ok(Log {
            success: answer.success,
            text: answer.text,
        })
    }
}

/// A `{{json .Config.Labels}}` answer as a map.
///
/// A `null` is an image with no labels — Docker's answer for a nil map — and it is an empty map here, so that
/// the caller has one shape to read rather than two.
fn parse_labels(text: &str) -> BTreeMap<String, String> {
    serde_json::from_str::<Option<BTreeMap<String, String>>>(text.trim())
        .ok()
        .flatten()
        .unwrap_or_default()
}

/// The ustar archive the daemon reads as a build context: `Dockerfile` (0644), `holosmith` (0755), then each of
/// `context`'s entries (0644).
///
/// Written by hand rather than through a `tar` crate, because this is the whole of what the daemon needs and a
/// dependency for eight entries is not worth one. **`uid`, `gid` and `mtime` are zero**, so the same Dockerfile,
/// the same binary bytes and the same context always produce the same archive: a build that depended on when it ran
/// would make every rebuild a different context for the daemon's cache.
///
/// The order is this signature's — the Dockerfile, the binary, then the context in its own order — and every entry
/// is a regular file named by its path. A context is a list and not a directory walk, so two builds of one tree hand
/// the daemon the same bytes in the same order.
///
/// The binary is read here, so a path that is not a file fails with a sentence before the daemon is asked
/// anything: a build from an archive with a missing entry would report a `COPY` failure inside the image, which
/// names the wrong thing.
pub fn archive(dockerfile: &str, context: &Context, binary: &Path) -> Result<Vec<u8>, String> {
    let program = std::fs::read(binary).map_err(|error| {
        format!(
            "the binary at {} could not be read ({error}): the build context is an archive holding the \
             Dockerfile and this program, so the archive cannot be written without it",
            binary.display()
        )
    })?;
    Ok(archive_bytes(dockerfile, context, &program))
}

/// The same archive from bytes the caller already holds.
///
/// One writer for the base recipe's context, which is the recipe and the program and nothing else.
pub(crate) fn archive_bytes(dockerfile: &str, context: &Context, program: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    push_entry(&mut out, "Dockerfile", 0o644, dockerfile.as_bytes());
    push_entry(&mut out, "holosmith", 0o755, program);
    for &(path, contents) in context {
        push_entry(&mut out, path, 0o644, contents.as_bytes());
    }
    // Two zero blocks end a tar archive: without them the daemon reads a truncated context.
    out.resize(out.len() + 1024, 0);
    out
}

/// One ustar entry: a 512-byte header, the data, and the zero padding that rounds it to a block.
///
/// One writer for every image built from a context, which is one place the header can be wrong: the daemon reads a
/// context it is handed, and a header written wrong here is written wrong in all of them.
fn push_entry(out: &mut Vec<u8>, name: &str, mode: u32, data: &[u8]) {
    // The name is 100 bytes with a NUL, and every name here is far shorter — the context's
    // Every entry name here is far shorter than the 100-byte field, so a longer one is a mistake
    // rather than an archive the daemon misreads.
    assert!(
        name.len() <= 100,
        "an entry name of {} bytes does not fit the header's 100-byte name field: writing it would overwrite the \
         mode, uid, gid and size fields behind it",
        name.len()
    );
    let mut header = [0_u8; 512];
    header[..name.len()].copy_from_slice(name.as_bytes());
    write_octal(&mut header[100..108], u64::from(mode));
    // uid, gid and mtime stay zero: see [`archive`] on why the same bytes must give the same archive.
    write_octal(&mut header[124..136], data.len() as u64);
    // The checksum is computed with its own field as eight spaces, which is the one field a tar header cannot
    // compute in the same pass as the others.
    header[148..156].fill(b' ');
    header[156] = b'0';
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");
    let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
    header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    out.extend_from_slice(&header);
    out.extend_from_slice(data);
    let padding = (512 - data.len() % 512) % 512;
    out.resize(out.len() + padding, 0);
}

/// One numeric header field: octal, zero-padded, with the NUL a ustar header ends it with.
///
/// The field's last byte is the NUL and the rest are digits, so an 8-byte field holds `%07o` — which is the
/// format ustar specifies and what every tar reads.
fn write_octal(field: &mut [u8], value: u64) {
    let width = field.len() - 1;
    let text = format!("{value:0width$o}");
    let bytes = text.as_bytes();
    field[..width].copy_from_slice(&bytes[bytes.len() - width..]);
    field[width] = 0;
}

/// The `docker build` argument vector, `-` last: the context is the archive on stdin.
///
/// `--build-arg` for every fact the Dockerfile labels with, in [`Expectation::build_args`]'s order, so the
/// image's labels are this binary's values and not a constant in a file.
///
/// **No other argument is passed, and that is a rule rather than an omission.** The arguments that are not labels are a
/// recipe's rust base and the base recipe's delegation extension: a *project's* recipe with a rust stage declares
/// `HOLOSMITH_RUST_IMAGE` and [`crate::projects::projectimage::Build::arguments`] fills it, and [`Expectation::build_args`] fills
/// [`SUBAGENTS_ARG`]. So a recipe is handed the arguments it declares and nothing else — a
/// `--build-arg` a recipe does not declare is a BuildKit warning over nothing.
///
/// **`no_cache` is `--force`'s, and it is a parameter rather than a decision here** because this function builds a
/// command line and not a policy: a build asking whether labels are current passes `false` — a rebuild it did not
/// ask for would re-run the toolchain's layers — while `image build --force` passes `true`, because skipping the
/// existence check is not rebuilding ([`NO_CACHE`]).
pub fn build_arguments(tag: &str, expectation: &Expectation, no_cache: bool) -> Vec<String> {
    build_arguments_with_cache(tag, expectation, no_cache, &[], classic_builder())
}

/// The `docker build` arguments with local-cache flags inserted before the stdin context.
pub fn build_arguments_with_cache(
    tag: &str,
    expectation: &Expectation,
    no_cache: bool,
    cache_args: &[String],
    classic: bool,
) -> Vec<String> {
    let mut arguments = build_head(tag, classic);
    if no_cache {
        arguments.push(NO_CACHE.to_string());
    }
    for (key, value) in expectation.build_args() {
        arguments.push("--build-arg".to_string());
        arguments.push(format!("{key}={value}"));
    }
    arguments.extend(cache_args.iter().cloned());
    arguments.push("-".to_string());
    arguments
}

/// The flag that makes a build ignore the layer cache: `--no-cache`, and the answer a `--force` gives.
///
/// It is a const rather than a literal in two places because two paths pass it — [`ensure`], which is the base
/// image's build, and [`crate::projects::imagebuild`], which is a project's — and a build that spelled the flag differently in one
/// of them would be a `--force` that rebuilt nothing. A build whose inputs are unchanged is otherwise answered entirely
/// from the layer cache, so every step reports `CACHED`, the same config is re-exported, and the tag is left exactly as
/// it was: `--force` without this is a no-op on the one thing it exists to change.
pub const NO_CACHE: &str = "--no-cache";

/// `build -t <tag>`: the two arguments every `docker build` in this tree starts with, plus the classic builder's
/// `--force-rm` when `classic` asks for it.
///
/// One function because two contexts follow it — an archive's `--build-arg`s and a trailing `-`, and a project's
/// directory — and a tag built with a different flag is a tag nothing finds afterwards. The builder mode is a
/// parameter so one build reads [`classic_builder`] once and passes the same decision to the plan and the arguments.
pub fn build_head(tag: &str, classic: bool) -> Vec<String> {
    let mut arguments = vec!["build".to_string(), "-t".to_string(), tag.to_string()];
    if classic {
        arguments.push(FORCE_RM.to_string());
    }
    arguments
}

/// Whether the Docker CLI in this process is the classic builder rather than BuildKit.
///
/// Sessions default to BuildKit (`session-init` sets `DOCKER_BUILDKIT=1`), and the Docker CLI shim overrides the
/// agent's proxy variables on the CLI child with the session's resolved pinned-proxy environment. `DOCKER_BUILDKIT=0`
/// remains an explicit classic-builder fallback. The classic builder keeps a failed `RUN`'s intermediate container
/// unless `--force-rm` is given, and that container holds the base image its tag names, so a later build cannot
/// make that base absent.
pub fn classic_builder() -> bool {
    std::env::var_os("DOCKER_BUILDKIT").is_some_and(|value| value == "0")
}

/// The flag that makes the classic builder remove an intermediate container even when its `RUN` failed.
///
/// Only the explicit `DOCKER_BUILDKIT=0` mode adds it; BuildKit removes failed intermediates without it.
pub const FORCE_RM: &str = "--force-rm";

/// The clause that names a build's whole log, when the build kept one, and nothing when it did not.
///
/// A failure's sentence carries the tail; the file carries the rest, and an operator who has to hunt for it has been
/// told half of what happened.
pub fn log_clause(log: Option<&Path>) -> String {
    match log {
        Some(path) => format!("; the whole build log is {}", path.display()),
        None => String::new(),
    }
}

/// The failing instruction and layer from a build's output, as one sentence.
///
/// BuildKit's failure prints the layer it stopped in (` > [2/2] RUN apk add …:`), the instruction it came from
/// with the whole Dockerfile around it (`   2 | >>> RUN apk add …`), and then the child's own last line. The
/// sentence keeps those three and drops the rest: the surrounding Dockerfile lines are the same in every
/// failure, and an operator pasting two hundred lines into a ticket has not been told which line is wrong.
///
/// Empty input still answers usefully: a daemon that said nothing is a build that failed without a reason, and
/// the sentence says so rather than starting with a colon.
///
/// A log [`unanswered_fetch`] reads as a pinned download that never arrived gets its own sentence, naming the host that
/// download reaches and the fact that the tree is not what failed — the words the images phase's exit 4 and the gate's
/// own line are about (ADR-0111).
pub fn failure(image: &str, text: &str) -> String {
    let layer = failing_layer(text).map(str::to_string);
    let instruction = marked_instruction(text).map(str::to_string);
    let last = text
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let last = clip(last, 300);
    let at = match (&layer, &instruction) {
        (Some(layer), Some(instruction)) => format!(" at {layer} ({instruction})"),
        (Some(layer), None) => format!(" at {layer}"),
        (None, Some(instruction)) => format!(" at `{instruction}`"),
        (None, None) => String::new(),
    };
    if last.is_empty() {
        return format!(
            "the build of {image} failed{at} and printed nothing, so no new image was tagged {image}"
        );
    }
    if let Some(fetch) = unanswered_fetch(text) {
        return format!(
            "the build of {image} failed{at} because a download it makes did not answer ({} serves {}): this is a \
             machine that could not reach that host and not a recipe or a tree that is wrong, and no new image was \
             tagged {image} — run it again when that host answers: {last}",
            fetch.host(),
            fetch.serves()
        );
    }
    format!("the build of {image} failed{at}, and no new image was tagged {image}: {last}")
}

/// The layer a failed build stopped in, from BuildKit's ` > [2/2] RUN …:` header and without its trailing colon.
fn failing_layer(text: &str) -> Option<&str> {
    text.lines()
        .find_map(|line| line.trim().strip_prefix("> "))
        .map(|rest| rest.trim().trim_end_matches(':'))
        .filter(|layer| !layer.is_empty())
}

/// The Dockerfile instruction BuildKit echoes for the step that failed, from its `   2 | >>> RUN …` line.
///
/// A build's log carries one instruction twice — this line and the `process "/bin/sh -c …"` line beside it — and a build
/// argument is its name in one of them and its value in the other. A signature reads this instruction, so what it matches
/// on has to be a piece of text both spellings keep — see [`Fetch::instruction`].
fn marked_instruction(text: &str) -> Option<&str> {
    text.lines()
        .find_map(|line| line.split_once(">>> ").map(|(_, rest)| rest.trim()))
        .filter(|instruction| !instruction.is_empty())
}

/// The instruction a failed build's log says it stopped at: the `>>>` line, else the layer header, else the process the
/// daemon could not finish.
///
/// One function because [`failure`] prints it and [`unanswered_fetch`] reads it: a signature naming a different
/// instruction than the sentence shows would be two readings of one log.
fn failing_instruction(text: &str) -> Option<&str> {
    marked_instruction(text)
        .or_else(|| failing_layer(text))
        .or_else(|| {
            text.lines().rev().find_map(|line| {
                line.split_once("process \"")
                    .map(|(_, rest)| rest.trim())
                    .filter(|process| !process.is_empty())
            })
        })
}

/// The pinned download an image build makes, one value per download.
///
/// A signature rather than a `bool`, because the facts that make a failed build *a host that did not answer* rather than
/// *a tree nobody passed* are the download's own: the host it reaches, what that host serves — which is what a failure's
/// sentence has to say, so one answer for every fetch would name the wrong host on half of them — and the instruction
/// that spends it, which is what keeps a failure in another `RUN` from being excused as this one's (ADR-0111).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fetch {
    /// The musl cross toolchain `docker/Dockerfile` fetches while this repository's project image builds: `curl`,
    /// retried, piped into `sha256sum -c -` (ADR-0120).
    CrossToolchain,
    /// pi, the base recipe's `npm install -g --omit=dev` of `@earendil-works/pi-coding-agent` at `compose.yaml's x-build-args`'s
    /// version, which is the first `RUN` a registry that is away fails (ADR-0167).
    Pi,
}

impl Fetch {
    /// The host the download reaches, which a build's log has to name.
    pub fn host(self) -> &'static str {
        match self {
            Fetch::CrossToolchain => "musl.cc",
            Fetch::Pi => "registry.npmjs.org",
        }
    }

    /// What that host serves, in the words a failed build's sentence says it in.
    pub fn serves(self) -> &'static str {
        match self {
            Fetch::CrossToolchain => "the pinned musl cross toolchain",
            Fetch::Pi => "the pinned pi package",
        }
    }

    /// The words the instruction that spends the download carries in a build's log, and the half of the signature that
    /// ties a failure to *this* download rather than to any other one that reached the same host.
    ///
    /// **The package's name and not its version**, because a build prints the install two ways: the echoed source line
    /// keeps the recipe's `${HOLOSMITH_PI_VERSION}`, and the process line carries the version the daemon resolved. Both
    /// keep the package's name, so the version is `compose.yaml's x-build-args`'s business ([`PI_ARG`] is how it arrives) and this is
    /// what a signature can hold. `curl` is the same kind of marker for the toolchain's fetch: an image whose own
    /// `curl` could not reach its own host is that image's failure, and its instruction is not this download's.
    pub fn instruction(self) -> &'static str {
        match self {
            Fetch::CrossToolchain => "curl",
            Fetch::Pi => PI_PACKAGE,
        }
    }

    /// Every pinned download, in the order a failed log is read for one.
    pub const ALL: [Fetch; 2] = [Fetch::CrossToolchain, Fetch::Pi];

    /// The word a session row's `status_fetch` column holds, and what a client reads back.
    ///
    /// A word of the download's own rather than its host's: the host is the sentence's business ([`Self::host`],
    /// [`Self::serves`] — `images::failure` names it), so what a row records is *which* download did not answer, and
    /// a stored host would make one spelling of a host into two.
    pub fn as_str(self) -> &'static str {
        match self {
            Fetch::CrossToolchain => "cross_toolchain",
            Fetch::Pi => "pi",
        }
    }

    /// The download `text` names, if this build knows one: [`Self::as_str`] read back.
    ///
    /// `None` for a word this release does not know, deliberately: a row a **newer** release wrote is read by this
    /// one (the migration rule is additive so a rollback is safe, ADR-0009), and a class this build cannot name is a
    /// sentence it cannot draw rather than a row it may refuse to read. The failure itself is `status_reason`'s and
    /// survives that either way.
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|fetch| fetch.as_str() == text)
    }

    /// Whether `text` is **this** download's signature: the host, the instruction that spends it, and the ending.
    fn did_not_answer(self, text: &str) -> bool {
        if !text.contains(self.host()) {
            return false;
        }
        if !failing_instruction(text)
            .is_some_and(|instruction| instruction.contains(self.instruction()))
        {
            return false;
        }
        match self {
            Fetch::CrossToolchain => match final_exit_code(text) {
                Some(code) => {
                    CURL_DID_NOT_ANSWER.contains(&code)
                        || (code == CURL_HTTP_ERROR && text.contains(CURL_DECLINED))
                }
                None => false,
            },
            // npm's status says only that npm failed — 1 is every failure it reports, a broken recipe's included — so
            // the ending it classifies is its own `code` line. The status is still read, because the build's own ending
            // is what ADR-0111 makes the anchor and never a diagnostic anywhere in the log.
            Fetch::Pi => {
                final_exit_code(text) == Some(NPM_FAILED)
                    && npm_error_code(text).is_some_and(|code| NPM_DID_NOT_ANSWER.contains(&code))
            }
        }
    }
}

/// The one spelling of the two words: a derive with `rename_all` would be a second place they live (the
/// [`crate::backend::Step`] precedent), and a row's `status_fetch` column and a client's key are the same word.
impl serde::Serialize for Fetch {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

/// The npm package pi's install names, and the one segment of the instruction both spellings a build prints keep.
///
/// The version is `compose.yaml's x-build-args`'s and is never written here — `tests/pin_single_source.rs` fails on a second copy of it
/// — so the package's name is what a signature can hold; `tests/images.rs` holds it to the recipe and to the pin.
const PI_PACKAGE: &str = "@earendil-works/pi-coding-agent@";

/// The exit status npm answers for every failure it reports: a broken recipe's, a version the registry does not have,
/// and a registry that did not answer alike.
///
/// It is the anchor rather than the classification, which is why [`Fetch::Pi`]'s signature needs both it and npm's own
/// code: `1` on its own is exactly what ADR-0111 refuses to read as an outage.
const NPM_FAILED: u8 = 1;

/// npm's own codes for a request that never got an answer: the name that did not resolve (`EAI_AGAIN`, `ENOTFOUND`),
/// the wait that ran out (`ETIMEDOUT`), the connection that broke or was refused (`ECONNRESET`, `ECONNREFUSED`), and the
/// registry declining (`E503`, npm's spelling of an HTTP 5xx).
///
/// These are **text** where curl's are statuses, and that is npm's shape rather than a choice: every npm failure ends the
/// child at [`NPM_FAILED`]. The allowlist is also the exclusion list, and that is the point of it — `E404` and `ETARGET`
/// (a package or version the registry does not have), `EUNSUPPORTEDPROTOCOL` and `EINTEGRITY` (a tarball that did not
/// match its digest) are the tree's defects, and a caller that read them as an outage would excuse a broken recipe as a
/// host being away.
const NPM_DID_NOT_ANSWER: [&str; 6] = [
    "EAI_AGAIN",
    "ENOTFOUND",
    "ETIMEDOUT",
    "ECONNRESET",
    "ECONNREFUSED",
    "E503",
];

/// curl's own exit statuses for a transfer that never arrived: 6 the name, 7 the connection, 28 the wait, 35 the TLS
/// handshake, 52 an empty reply, 56 a broken one.
///
/// These are *statuses* rather than log text because [`unanswered_fetch`] reads the failing child's own code, which is
/// the one fact in a build's log that cannot also be a retried attempt's: a host's away time makes curl print a
/// diagnostic and then carry on, so a fetch that retried and succeeded leaves `curl: (7) …` behind. A proxy refusal
/// (`5`) is absent: an image build here sets no proxy, so that ending cannot occur, and a fixture for it would invent a
/// log shape.
const CURL_DID_NOT_ANSWER: [u8; 6] = [6, 7, 28, 35, 52, 56];

/// curl's `-f` status for an HTTP error: the host answered with a code, which is a fetch that did not answer only when
/// that code was a 5xx — the host declining (see [`CURL_DECLINED`]).
///
/// **404 is deliberately not here.** `returned error: 404` is the recipe asking for a tarball the host does not have,
/// which is this tree's defect and must stay one: the classification exists to tell a build that never got its bytes
/// from a build whose recipe names a file that is not there.
const CURL_HTTP_ERROR: u8 = 22;

/// curl's `-f` message for an HTTP 5xx (`returned error: 503`): the half of [`CURL_HTTP_ERROR`] that is the host's, as
/// opposed to the recipe's.
const CURL_DECLINED: &str = "returned error: 5";

/// Which pinned download a failed build's log says **did not answer**, if any.
///
/// The builds this classifies reach two hosts while an image builds: `docker/Dockerfile` — this repository's own project
/// recipe — fetches the musl cross toolchain from musl.cc, and the base recipe installs pi from npm's registry
/// (ADR-0167). An image build is only as available as those hosts, so a minute of either being away is a build that
/// failed — and a gate that read that as a tree nobody passed would record a refusal nobody made (ADR-0111).
///
/// **Three facts, and the last two are the fetch's own.** The log has to name the host the download reaches; the
/// instruction the build stopped at has to be the one that spends that download; and the ending has to be that fetch's
/// kind of ending. The first alone is a false positive — a compile error can quote a URL, and a project's own `npm ci`
/// reaches the same registry — and the second alone is text any recipe carries.
///
/// **A diagnostic anywhere in the log is never read.** Every layer's output arrives in one text, and both children print
/// their away-diagnostics for attempts that then **succeeded**: curl's `--retry-all-errors` retries, and npm retries a
/// request it could not complete. A later layer that fails for a reason the tree owns — a compile error, a `COPY` of a
/// file the archive does not carry, a crate the vendored set does not hold — would otherwise be excused as an outage, and
/// a reproducible tree defect would go unreported while a host is flaky. So the ending is read from the build's last
/// status ([`final_exit_code`]) and, for npm, from the last `npm error code <CODE>` line, which is npm's own
/// classification of the failure it reported.
///
/// **A digest that did not match is a real defect** and is excluded even when a retried attempt printed a connection
/// error first: the bytes arrived and were not the pinned ones, which is what the pin is for.
pub fn unanswered_fetch(text: &str) -> Option<Fetch> {
    if text.contains("did NOT match") {
        return None;
    }
    Fetch::ALL
        .into_iter()
        .find(|fetch| fetch.did_not_answer(text))
}

/// npm's own classification of the failure it reported: the `<CODE>` of the **last** `npm error code <CODE>` line, or
/// its `npm ERR! code <CODE>` spelling before npm 9, with BuildKit's `#8 0.512 ` prefix read off first.
///
/// The last, for [`final_exit_code`]'s reason: a log is every layer's, so an earlier npm error in another layer is not
/// what this build ended on. npm's retries are a `warn` and never a code, so an attempt npm performed and then survived
/// leaves none behind.
fn npm_error_code(text: &str) -> Option<&str> {
    text.lines()
        .filter_map(|line| {
            let line = without_layer_prefix(line).unwrap_or(line).trim();
            let rest = line
                .strip_prefix("npm error code ")
                .or_else(|| line.strip_prefix("npm ERR! code "))?;
            let code = rest.trim();
            (!code.is_empty()).then_some(code)
        })
        .next_back()
}

/// The marker the project recipe prints on stderr when a pinned fetch's certificate could not be verified, and the one
/// phrase [`certificate_warnings`] reads a build's log for.
///
/// It is a constant rather than a literal because places have to agree on it: the recipe's `echo` (in
/// `docker/Dockerfile`, asserted to carry this text by `tests/images.rs`), the reader below, and an operator who greps
/// a build's output for it. The line continues with the curl status and what the fallback is; the marker is only the
/// part that says what happened.
pub const CERTIFICATE_WARNING: &str = "warning: musl.cc's certificate did not verify";

/// The clause a build's sentence gains when its log carried [`CERTIFICATE_WARNING`].
///
/// The same fact as the recipe's line, in the sentence's own voice, because the two reach different readers: the sink
/// may be silent while the sentence is what a caller prints (ADR-0116 D3). It names the tarball without a count
/// because one fetch falling back or both is the build's own business, and the clause is one clause either way.
///
/// One sentence carries it, [`ensure`]'s, over the base image's build.
pub(crate) const CERTIFICATE_CLAUSE: &str = "; musl.cc's certificate did not verify, so the pinned tarball was fetched \
                                              without verification and its digest matched";

/// The certificate warnings a build printed, as the phrases a [`Progress`] sink repeats.
///
/// The project recipe fetches both musl cross toolchains from musl.cc while the image builds (ADR-0111), and a host whose
/// certificate cannot be verified is a fetch they retry with `--insecure` — only when curl's own status says the
/// certificate is what failed (ADR-0116). That is safe because the tarball is pinned by SHA-256 in the same
/// instruction: the pin, not the certificate, decides what lands in `/opt`. It is still a fact an operator has to be
/// told — a fallback nobody hears about is the silent kind this repository does not do — so [`ensure`] replays these
/// lines through the sink a step already has, and carries [`CERTIFICATE_CLAUSE`] in its sentence.
///
/// **The marker has to begin the line, not merely appear in it.** BuildKit prefixes a child's every output line with
/// `#8 0.512 `, and it also echoes the instruction that failed (`#8 [4/9] RUN …`, ` > [4/9] RUN …`, `  76 | >>> RUN …`)
/// and the shell in its last `did not complete successfully` line — every one of which carries the whole `RUN`, the
/// `echo` and all. A text search over the log would read those echoes back as warnings.
pub fn certificate_warnings(text: &str) -> Vec<String> {
    text.lines()
        .map(|line| without_layer_prefix(line).unwrap_or(line).trim())
        .filter(|line| line.starts_with(CERTIFICATE_WARNING))
        .map(str::to_string)
        .collect()
}

/// `line` without BuildKit's `#8 0.512 ` prefix: the layer the child ran in, and how long it had been running when the
/// line arrived.
///
/// `None` for every line that is not a child's output, which is the half [`certificate_warnings`] leans on: the
/// build's own header (`#0 building with …`) has no duration, and the instruction BuildKit echoes (`#8 [4/9] RUN …`)
/// has a layer number where the duration would be. A log that carries no prefixes at all (a stand-in's) is answered by
/// every line as it stands.
fn without_layer_prefix(line: &str) -> Option<&str> {
    let (layer, rest) = line.strip_prefix('#')?.split_once(' ')?;
    if layer.is_empty() || !layer.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let (elapsed, rest) = rest.split_once(' ')?;
    let duration = !elapsed.is_empty()
        && elapsed
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.');
    duration.then_some(rest)
}

/// The exit status of the child the build stopped at: `N` from the **last** `did not complete successfully: exit
/// code: N` line in `text`, which BuildKit prints on a failed build's last line.
///
/// The last one because the log is every layer's, so an earlier layer can carry a status of its own (`#8 ERROR: process
/// …`). `None` is a failure that names no status at all — a `COPY` of a file the context does not carry is one — and
/// that is a build the recipe or the tree failed, not a fetch.
fn final_exit_code(text: &str) -> Option<u8> {
    text.lines()
        .filter_map(|line| line.split_once("did not complete successfully: exit code: "))
        .filter_map(|(_, rest)| {
            rest.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse()
                .ok()
        })
        .next_back()
}

/// Why an image build the step asked for left no image: the sentence to print, and whether the thing that failed was a
/// **pinned fetch that did not answer** rather than the recipe or the tree.
///
/// The second field is what an image build turns into [`FETCH_UNANSWERED`] — `holosmith image build` and the other
/// build paths alike — and `scripts/verify.sh` into a line that measured nothing (ADR-0111). It is `None`
/// for every failure that is the tree's — a compile error, a `COPY` of a file the context does not carry, a tarball
/// that failed its digest, a daemon that would not build — because those are exit 1's, and a caller that could not
/// tell them apart would excuse a broken recipe as an outage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildError {
    /// The stable refusal code the broker answers with; the CLI ignores it.
    pub code: &'static str,
    pub sentence: String,
    pub fetch: Option<Fetch>,
}

impl BuildError {
    /// One build error with its stable code and no fetch classification.
    pub fn new(code: &'static str, sentence: impl Into<String>) -> Self {
        Self {
            code,
            sentence: sentence.into(),
            fetch: None,
        }
    }

    /// The sentence alone, with no fetch implicated: the shape every arm that is not a failed build needs.
    fn of(sentence: String) -> Self {
        Self::new("build_failed", sentence)
    }
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.sentence)
    }
}

impl From<String> for BuildError {
    fn from(sentence: String) -> Self {
        Self::of(sentence)
    }
}

/// `text` cut to `limit` characters, with an ellipsis when it was longer.
///
/// Characters rather than bytes: a clipped sentence is a line an operator reads, and half a multi-byte character
/// is not one. The count is generous because a compile error is one line and a Docker error is a paragraph.
fn clip(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let kept: String = text.chars().take(limit).collect();
    format!("{kept}…")
}

/// One image's state, as step 3's read found it.
///
/// The `String` in `Missing` and `Stale` is the **reason a build is needed**, in the words the line will print:
/// a read that answered `false` would leave the operator asking why a build wants to make an image that is
/// already there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Current,
    Missing(String),
    Stale(String),
}

/// Read one image's labels and compare them with `expectation`.
///
/// The tag comes from the expectation ([`Expectation::tag`]) and not from `kind.image()`, so the image read is the
/// image of the version being judged: the expectation's version is what the next boot will run.
///
/// Every arm is an answer: a daemon that cannot answer becomes a `Missing`/`Stale` carrying what it said, because
/// a read that failed would stop the images phase in a *plan* — and a plan's whole job is to print the
/// plan, including the plan for a machine it cannot fully measure. The `Result` this once had never carried an
/// `Err`, and a signature that promises an error nothing produces invites a caller's dead arm.
pub fn read(images: &dyn Images, expectation: &Expectation) -> Status {
    let image = expectation.tag();
    match images.labels(&image) {
        Ok(Some(labels)) if expectation.unbuilt(&labels) => Status::Stale(format!(
            "{image} carries no Holosmith labels, so it was not built from version {}'s Dockerfile",
            expectation.version
        )),
        Ok(Some(labels)) => {
            let mismatches = expectation.mismatches(&labels);
            if mismatches.is_empty() {
                Status::Current
            } else {
                Status::Stale(format!(
                    "{image} does not match version {}: {}",
                    expectation.version,
                    mismatches.join("; ")
                ))
            }
        }
        Ok(None) => Status::Missing(format!("{image} is not on this machine")),
        // There but unreadable is not "absent": the image is there, and what cannot be compared is a build.
        Err(said) => Status::Stale(format!(
            "{image} is there, but its labels could not be read ({said})"
        )),
    }
}

/// The architecture guard: `Ok(Docker's word)` when the daemon builds for this binary's target.
///
/// The daemon's architecture is not this binary's by definition. A `docker_host` may point at a socket on
/// another machine, and an image built there has a base for that machine: an `arm64` image on an `x86_64`
/// machine is one no session there can run, and the failure would arrive at a container start rather than as a
/// refused build. So both are compared by their **architecture** words — Docker's `amd64`/`arm64` and the
/// target triple's `x86_64`/`aarch64` — before the first build, and anything else is compared verbatim rather
/// than guessed at.
pub fn architecture(images: &dyn Images, target: &str) -> Result<String, String> {
    // A daemon that cannot answer is the same failure as a mismatch and needs the same sentence's subject: the image
    // nothing will build. Docker's own words about `docker version` name none of them.
    let arch = images.daemon_arch().map_err(|said| {
        format!(
            "no image was built, because this machine's daemon did not say which architecture it builds for \
             ({said}): {} is built here, and a build for another architecture is an image this machine's sessions \
             cannot run",
            base_image()
        )
    })?;
    architecture_for(&arch, target)
}

/// Compare a daemon's architecture word (`amd64`/`arm64`) with a compiled target triple's (`x86_64`/`aarch64`).
pub fn architecture_for(arch: &str, target: &str) -> Result<String, String> {
    let binary = target.split('-').next().unwrap_or(target);
    let built = match arch {
        "amd64" => "x86_64",
        "arm64" => "aarch64",
        other => other,
    };
    if built == binary {
        return Ok(arch.to_string());
    }
    Err(format!(
        "this binary is {binary} and this machine's daemon builds {arch}: {} would be a {arch} image this \
         {binary} machine cannot run — build this machine's artifact, or use the artifact built for {built}",
        base_image()
    ))
}

/// Build the images `pending` names, answering the line's sentence; `Err` is the step's failure.
///
/// The guard runs once, before the first build, because every image is built by the same daemon and one mismatch is
/// enough to stop.
///
/// `release` is the version the image is built **for** and `binary` the bytes that go inside it: the two cannot
/// be given from different versions, which is the defect this parameter exists to prevent.
///
/// **`label` and `progress` are how a minutes-long build says it is working.** The label is the caller's spelling of
/// this step and is passed in rather than composed here, because this module knows which images it builds and
/// nothing about the run's step numbering. The two notes are one before a build and one after it, and the second one
/// carries the answer's word — `built <tag>` or `did not build <tag>` — because the step's own report line, which is
/// where the reason is, does not arrive until the step is over.
///
/// The two of them are two parameters rather than one because a sink outlives a step — the caller's is one for the
/// whole run and this module is handed it for the length of a step — which is also what takes this signature past the
/// count clippy wants.
///
/// `Err` is a [`BuildError`]: the sentence, and which pinned download did not answer when one did — the one failure here
/// that is the machine's network rather than the tree's ([`unanswered_fetch`] reads it out of the log, and the image
/// phase is where it becomes an exit code).
///
/// The sentence also carries a `; …` clause when a build's log carried a certificate warning ([`CERTIFICATE_CLAUSE`]):
/// the sink is `install`'s, and a verb that passes [`crate::progress::Silent`] has no other way to say it (ADR-0116 D3).
///
/// **`log` is where each build's whole output is kept, when somebody will read it.** A silent caller keeps nothing —
/// its sentence is the whole of what it prints — and a session's lazy build keeps `<data>/images/<repository>.log`,
/// because the sentence it puts on the row is a bounded tail and an operator who has to hunt for the rest has been
/// told half of what happened ([`log_clause`]).
///
/// **`no_cache` is `image build --base --force`'s and nothing else's.** A build deciding whether an image is current
/// passes `false`: it builds because a label said the image is not this binary's, and re-running the base's apt line
/// and pi install over a cache that answers every step would cost minutes for nothing. The one caller that passes
/// `true` is `imagebuild::base`, on `Currency::Forced` — and it is what makes that flag's promise hold
/// ([`NO_CACHE`]).
///
/// `classic` is the caller's one read of [`classic_builder`], passed so the plan and the argument vector cannot
/// disagree if the environment changes between them.
#[allow(clippy::too_many_arguments)]
pub fn ensure(
    images: &dyn Images,
    binary: &Path,
    digest: &str,
    release: &dyn Release,
    pending: &[(Kind, String)],
    label: &str,
    log: Option<&Path>,
    no_cache: bool,
    classic: bool,
    cache_args: &[String],
    progress: &mut dyn Progress,
) -> Result<String, BuildError> {
    if pending.is_empty() {
        return Ok("no image needed building".to_string());
    }
    // The daemon's architecture is the *building* machine's fact, so the running binary's target is what is
    // compared with it: the binary being built is this machine's build and runs nowhere else.
    architecture(images, env!("HOLOSMITH_TARGET"))
        .map_err(|sentence| BuildError::new("architecture_mismatch", sentence))?;
    // Once for the whole step, however many builds warned and however many of a recipe's two fetches fell back: the
    // clause is the sentence's, and one step is one sentence. The sink still hears every line.
    let mut warned = false;
    for (kind, _) in pending {
        let expectation = Expectation::of_release(*kind, release, digest);
        let tag = expectation.tag();
        let archive = archive(kind.dockerfile(), &[], binary)?;
        let arguments =
            build_arguments_with_cache(&tag, &expectation, no_cache, cache_args, classic);
        progress.note(label, &format!("building {tag}"));
        let built = images.build(&tag, Input::Archive(&archive), &arguments, log);
        // A daemon that could not run the build at all did not build the image either.
        let success = built.as_ref().is_ok_and(|log| log.success);
        // A build that survived a certificate it could not verify is a build an operator has not heard about: the
        // recipe printed the line and this sink is the one the step already has (ADR-0116). Only on success — a failed
        // build's sentence is the whole of what it says, and the warning is not what went wrong.
        if success && let Ok(log) = &built {
            for warning in certificate_warnings(&log.text) {
                progress.note(label, &warning);
                warned = true;
            }
        }
        progress.note(
            label,
            &format!("{} {tag}", if success { "built" } else { "did not build" }),
        );
        match built? {
            Log { success: true, .. } => {}
            Log {
                success: false,
                text,
            } => {
                return Err(BuildError {
                    code: "build_failed",
                    sentence: format!("{}{}", failure(&tag, &text), log_clause(log)),
                    fetch: unanswered_fetch(&text),
                });
            }
        }
    }
    let tags: Vec<String> = pending
        .iter()
        .map(|(kind, _)| kind.image_of(release.version()))
        .collect();
    let sentence = format!(
        "built {} image{}: {}",
        tags.len(),
        if tags.len() == 1 { "" } else { "s" },
        tags.join(", ")
    );
    // Byte-identical when nothing warned, because every assertion about this sentence is about that shape.
    Ok(if warned {
        format!("{sentence}{CERTIFICATE_CLAUSE}")
    } else {
        sentence
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_classic_builder_build_removes_its_failed_intermediates_and_buildkit_does_not() {
        assert!(build_head("x", true).contains(&FORCE_RM.to_string()));
        assert!(!build_head("x", false).contains(&FORCE_RM.to_string()));
    }

    #[test]
    fn local_cache_arguments_sit_before_the_stdin_context() {
        let release = CurrentRelease::current();
        let expectation = Expectation::of_release(Kind::Base, &release, &"0".repeat(64));
        let cache = vec![
            "--cache-from".to_string(),
            "type=local,src=/cache/base".to_string(),
            "--cache-to".to_string(),
            "type=local,dest=/cache/base,mode=max".to_string(),
        ];
        let arguments =
            build_arguments_with_cache(&expectation.tag(), &expectation, false, &cache, false);
        let tail = &arguments[arguments.len() - cache.len() - 1..];
        assert_eq!(tail[0], cache[0]);
        assert_eq!(tail.last().map(String::as_str), Some("-"));
        assert!(
            !arguments[..arguments.len() - cache.len() - 1]
                .iter()
                .any(|argument| argument.starts_with("--cache-"))
        );
    }

    #[test]
    fn port_images_preserves_local_cache_flags_in_its_build_request() {
        let release = CurrentRelease::current();
        let expectation = Expectation::of_release(Kind::Base, &release, &"0".repeat(64));
        let cache = vec![
            "--cache-from".to_string(),
            "type=local,src=/cache/base".to_string(),
            "--cache-to".to_string(),
            "type=local,dest=/cache/base,mode=max".to_string(),
        ];
        let arguments =
            build_arguments_with_cache(&expectation.tag(), &expectation, true, &cache, false);
        let request = build_request_from_args(
            &expectation.tag(),
            Input::Archive(b"archive"),
            &arguments,
            None,
        )
        .expect("the arguments build a request");
        assert!(request.no_cache, "the no-cache flag was lost");
        assert_eq!(request.cache_from, ["type=local,src=/cache/base"]);
        assert_eq!(
            request.cache_to.as_deref(),
            Some("type=local,dest=/cache/base,mode=max")
        );
        assert!(
            matches!(request.source, crate::docker::BuildSource::Archive(_)),
            "the archive context was lost"
        );
    }

    #[test]
    fn sha256_matches_the_standards_vectors() {
        // FIPS 180-4's own examples — the empty message, one single-block message, and one whose padding crosses a
        // block boundary (which is what catches an off-by-one in the length field). The label's value is only as
        // trustworthy as this function, and an operator can check it with `sha256sum` on the artifact.
        for (input, wanted) in [
            (
                "",
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
            (
                "abc",
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ),
            (
                "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
                "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
            ),
        ] {
            assert_eq!(hex(&sha256(input.as_bytes())), wanted, "{input:?}");
        }
    }

    /// The line the project recipe prints when curl's status says the certificate is what failed, as the shell writes it: the
    /// marker, the status that took the fallback, and what the fallback is.
    fn warning_line(status: u8) -> String {
        format!(
            "{CERTIFICATE_WARNING} (curl exit {status}): retrying that URL without certificate verification, and the pinned digest decides"
        )
    }

    /// The fetch instruction the project recipe carries, as BuildKit echoes it back: the layer's own name line, the instruction
    /// with the whole `RUN` around it — `echo` and marker included — and nothing that is a child's output.
    fn echoed_instruction(status: u8) -> String {
        format!(
            "#8 [4/9] RUN if curl -fsSL -o /tmp/musl.tgz https://musl.cc/x86_64-linux-musl-cross.tgz; then :; else \
             status=$?; case $status in 51|60|77|83) echo \"{CERTIFICATE_WARNING} (curl exit $status): retrying that URL \
             without certificate verification, and the pinned digest decides\" >&2 ;; *) exit $status ;; esac; \
             curl -fsSL --insecure -o /tmp/musl.tgz https://musl.cc/x86_64-linux-musl-cross.tgz; fi\n \
             > [4/9] RUN if curl -fsSL -o /tmp/musl.tgz https://musl.cc/x86_64-linux-musl-cross.tgz; then :; else \
             echo \"{CERTIFICATE_WARNING} (curl exit $status): …\" >&2 ;; esac; fi:\n \
              76 | >>> RUN if curl -fsSL -o /tmp/musl.tgz https://musl.cc/x86_64-linux-musl-cross.tgz; then :; else \
             echo \"{CERTIFICATE_WARNING} (curl exit $status): …\" >&2 ;; esac; fi\n \
             ERROR: failed to build: failed to solve: process \"/bin/sh -c if curl … echo \"{CERTIFICATE_WARNING} …\" >&2 ;; \
             esac\" did not complete successfully: exit code: {status}"
        )
    }

    #[test]
    fn the_certificate_warning_is_read_from_a_builds_output_and_not_from_its_echoed_instruction() {
        // The recipes fall back to an unverified fetch only when curl's status says the certificate is what failed, and
        // a fallback an operator never hears about is the silent kind (ADR-0116). The build's log holds two kinds of
        // line carrying the same words: the child's own output, and BuildKit's echoes of the instruction — one of them
        // the whole `RUN`, `echo` and all. Only the first is a warning.
        let said = warning_line(60);
        let log = format!(
            "{}\n#8 0.512 {said}\n\
             #8 8.204 /tmp/musl.tgz: OK\n\
             #8 DONE 9.1s",
            echoed_instruction(60)
        );
        assert_eq!(
            certificate_warnings(&log),
            [said],
            "the log's warning line and its echoed instruction are not told apart: {log}"
        );
        // A line whose marker has no BuildKit prefix in front of it is a warning too: the prefix is the daemon's
        // spelling, not the recipe's.
        assert_eq!(
            certificate_warnings(&warning_line(51)),
            [warning_line(51)],
            "a warning line without a layer prefix is not read"
        );
        // Both toolchains' fetches in one build are two warnings, in the order they were printed.
        assert_eq!(
            certificate_warnings(&format!(
                "#8 0.512 {}\n#9 0.512 {}",
                warning_line(60),
                warning_line(83)
            )),
            [warning_line(60), warning_line(83)]
        );
        // A build that fell back is not the only shape: a log with no warning says nothing, and neither does an empty
        // one.
        assert!(certificate_warnings("#8 DONE 9.1s").is_empty());
        assert!(certificate_warnings("").is_empty());
    }

    #[test]
    fn a_certificate_warning_leaves_every_failures_classification_where_it_was() {
        // The warning is a fact about a fetch that ran; it is not evidence about how the build ended. A log that fell
        // back and then failed for a reason the tree owns is still the tree's — a compile error or a tarball that
        // arrived and was not the pinned one — and must not be excused as a host that did not answer (ADR-0111's rule,
        // which the fallback does not widen).
        let warned = format!("#8 0.512 {}\n", warning_line(60));
        for (said, tail) in [
            (
                "a compile error after the fallback",
                "#9 ERROR: process \"/bin/sh -c cargo build\" did not complete successfully: exit code: 1",
            ),
            (
                "a tarball that failed its digest after the fallback",
                "#9 0.512 sha256sum: WARNING: 1 computed checksum did NOT match\n\
                 #9 ERROR: process \"/bin/sh -c echo c5d4… | sha256sum -c -\" did not complete successfully: exit code: 1",
            ),
        ] {
            let log = format!("{warned}{tail}");
            assert!(
                unanswered_fetch(&log).is_none(),
                "{said} reads as a fetch that did not answer: {log}"
            );
            assert!(
                !failure("agent-image:0.1.0", &log).contains("did not answer"),
                "{said} is reported as a host that did not answer: {}",
                failure("agent-image:0.1.0", &log)
            );
            // And the warning is still there to replay, so silencing the classification does not silence the fact.
            assert_eq!(certificate_warnings(&log).len(), 1, "{said}");
        }
    }

    /// The daemon [`ensure`] asks, and the two questions it never has to answer here: `pending` is handed in, so the
    /// labels are not read, and a build is asked only to answer with `log`, successful.
    struct WarningBuilds {
        log: String,
    }

    impl Images for WarningBuilds {
        fn daemon_arch(&self) -> Result<String, String> {
            // This machine's own word, so the architecture guard passes: every arm here is about the sentence rather
            // than about a daemon that builds for something else.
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
            Ok(Log {
                success: true,
                text: self.log.clone(),
            })
        }
    }

    /// What [`ensure`] told a sink, in the order it told it.
    #[derive(Default)]
    struct Notes(Vec<String>);

    impl Progress for Notes {
        fn note(&mut self, label: &str, phrase: &str) {
            self.0.push(format!("[{label}] {phrase}"));
        }
    }

    #[test]
    fn a_build_that_fell_back_to_an_unverified_fetch_says_so_in_the_sentence_once() {
        // Step 3's sentence is the whole of what a verb passing `Silent` prints about the step, so the fact cannot live in
        // the sink alone (ADR-0116 D3). Both toolchains' fetches in one recipe print the same line, and a second build
        // prints it again — four lines here — so the clause appears once for the whole step, not once per line: the
        // sentence says the fact once, and the sink still hears every line the builds printed.
        let pending = [(
            Kind::Base,
            "holosmith-base is not on this machine".to_string(),
        )];
        // The archive carries the Dockerfile and a binary read from a path, which is the one thing this needs from the
        // filesystem: a manifest is a file every crate has and its bytes are read, not inspected.
        let binary = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let release = CurrentRelease::current();
        let digest = "0".repeat(64);
        let tags = Kind::Base.image_of(&release.version);

        let mut sink = Notes::default();
        let sentence = ensure(
            &WarningBuilds {
                log: format!(
                    "#8 0.512 {}\n#9 0.512 {}\n#8 DONE 9.1s",
                    warning_line(60),
                    warning_line(60)
                ),
            },
            &binary,
            &digest,
            &release,
            &pending,
            "images",
            None,
            false,
            false,
            &[],
            &mut sink,
        )
        .expect("a successful build is not an error");
        assert_eq!(
            sentence,
            format!(
                "built 1 image: {tags}; {}",
                CERTIFICATE_CLAUSE.trim_start_matches("; ")
            ),
            "the sentence does not carry the certificate's clause exactly once: {sentence}"
        );
        // The install path is unchanged: every line the builds printed is a note of its own.
        assert_eq!(
            sink.0
                .iter()
                .filter(|note| note.contains(CERTIFICATE_WARNING))
                .count(),
            2,
            "the sink was not told each warning line: {:?}",
            sink.0
        );

        // And a build that warned nothing answers the sentence it always did, byte for byte: every assertion about it is
        // about that shape.
        let mut sink = Notes::default();
        assert_eq!(
            ensure(
                &WarningBuilds {
                    log: "#8 DONE 9.1s".to_string(),
                },
                &binary,
                &digest,
                &release,
                &pending,
                "images",
                None,
                false,
                false,
                &[],
                &mut sink,
            )
            .expect("a successful build is not an error"),
            format!("built 1 image: {tags}"),
            "the clause appears over a build that warned nothing"
        );
    }
}
