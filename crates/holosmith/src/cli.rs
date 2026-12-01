//! The command line. Phase 1 adds `doctor`, `key set` and the rest of `config`.

use std::ffi::OsString;
use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::runtime::Backend;

#[derive(Debug, Parser)]
#[command(name = "holosmith", version, about = "Run Holosmith")]
pub struct Cli {
    /// Path to the config file (default: ~/.config/holosmith.toml, in the home of the account this runs as).
    #[arg(long, global = true, value_name = "PATH")]
    pub config: Option<PathBuf>,

    #[command(subcommand)]
    pub cmd: Cmd,
}

#[derive(Debug, Subcommand)]
pub enum Cmd {
    /// Run the control listener in the foreground until SIGTERM or SIGINT.
    Serve {
        /// Port for the control listener; the control origin's port follows it.
        #[arg(long, value_name = "PORT")]
        port: Option<u16>,
        /// Data root for this run, instead of the one in the config file.
        #[arg(long, value_name = "PATH")]
        data_dir: Option<PathBuf>,
        /// Directory the admin socket (`holosmith drain`) lives in, instead of `/run/holosmith`.
        #[arg(long, value_name = "PATH")]
        admin_dir: Option<PathBuf>,
        /// Which backend runs sessions.
        #[arg(long, value_enum, value_name = "BACKEND")]
        backend: Option<Backend>,
    },
    /// Version, git tag, pinned pi version, schema version.
    Version {
        /// Print one line of JSON instead of `key value` lines.
        #[arg(long)]
        json: bool,
    },
    /// Check, print or edit the machine's config file.
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
    /// Run one of the proxies, in the foreground. Used inside containers.
    Proxy {
        #[command(subcommand)]
        which: ProxyAction,
    },
    /// Whether this machine is fit to run sessions.
    Doctor {
        /// The list `serve` refuses on, with no container: what the unit file runs as `ExecStartPre`.
        /// This is the default when neither flag is given.
        #[arg(long, conflicts_with = "full")]
        quick: bool,
        /// Everything `--quick` has, plus the network self-test, the proxies and the agent image's pi version.
        #[arg(long)]
        full: bool,
        /// Read the quick list the way `scripts/deploy.sh`'s preflight phase reads it: a held port, a wrong mode in
        /// the install tree and a `current` that does not resolve are what that run repairs, so they are remarks here
        /// and the exit code answers only the findings it cannot repair.
        ///
        /// It implies `--quick`, which is already this verb's default, and it means nothing with `--full` — that
        /// depth is the machine *after* a start, where a held port is the pass. A caller reads the exit code, so
        /// this mode answers one: 0 when an install could go ahead on this machine, 1 when it could not.
        #[arg(long, conflicts_with = "full")]
        deploy: bool,
        /// The root to examine instead of `HOLOSMITH_ROOT`'s — the directory the data root, the release tree and
        /// the unit live under. The config is `--config`'s, because it is not part of the root.
        #[arg(long, value_name = "DIR")]
        root: Option<PathBuf>,
    },
    /// Store, list or forget this machine's model provider keys and tool keys.
    Key {
        #[command(subcommand)]
        action: KeyAction,
    },
    /// Container helpers, used inside a session's container.
    Container {
        #[command(subcommand)]
        action: ContainerAction,
    },
    /// Own a terminal in a session's container, run one program on it, and carry the server's frames to it.
    ///
    /// This is a session's container main process: it allocates the pty, starts `pi` on the slave with the slave as
    /// its controlling terminal, writes the frames its stdin carries to the master and copies the master's bytes to
    /// its stdout, then exits with the program's status. It is a subcommand of the binary the container mounts rather
    /// than a second artifact, so the helper and the server cannot disagree about a protocol version.
    ///
    /// Its stdout is the terminal's bytes and nothing else; its stdin is frames — a tag byte, a big-endian four-byte
    /// length, then the payload. Closing its stdin ends the session, as a closed pipe has always ended an attached
    /// `docker run`.
    Pty {
        /// The frame protocol's version. There is no negotiation: both ends ship in this one binary, so a version
        /// this build does not know is refused with one sentence.
        #[arg(long, value_name = "N")]
        protocol: u32,
        /// The program to run on the terminal, after `--`.
        #[arg(
            trailing_var_arg = true,
            allow_hyphen_values = true,
            value_name = "PROGRAM"
        )]
        command: Vec<OsString>,
    },
    /// Run the smoke run against a candidate binary: a promotion's go/no-go (ADR-0081).
    ///
    /// The promotion's go/no-go: it starts the binary named by `--binary` as a `serve` with a smoke config — its own
    /// port, its own temporary roots, `smoke_` in front of every container and network it names — creates a session
    /// whose container runs the terminal's helper with pi on the pty it owns, judges the launch line, the terminal's
    /// bytes and the exit, deletes it, and answers 0 when the candidate passed, 1 when a measurement failed and 2 when
    /// the run could not happen at all.
    Smoke {
        /// The binary to test. Absent means this executable.
        #[arg(long, value_name = "PATH")]
        binary: Option<PathBuf>,
        /// The directory the smoke run's config, data root and scratch repository live under. Absent means
        /// `<data_root>/smoke`, which is the one directory the config already guarantees the daemon can see.
        #[arg(long, value_name = "DIR")]
        root: Option<PathBuf>,
    },
    /// What this machine is and what it is doing: role, version, uptime, session counts, the proxies, and the
    /// health of the machines registered with it.
    ///
    /// With `--wait` it does one job instead: it polls `/api/health` until a process that started after `--since`
    /// answers, so a script that has just restarted the unit can ask one question and read one exit code.
    Status {
        /// Wait this long for a process younger than `--since` to answer `/api/health` (`30s`, `2m`).
        #[arg(long, value_name = "DURATION", value_parser = parse_wait)]
        wait: Option<std::time::Duration>,
        /// The unix second the answering process must have started after — when the restart was asked for.
        ///
        /// Absent means the moment the wait began. A process started after it is the only evidence that something
        /// new is serving: every build of this program reports the same version, so the version alone would be
        /// satisfied by the process the restart replaced.
        #[arg(long, value_name = "UNIX", requires = "wait")]
        since: Option<u64>,
    },
    /// The server's log from journald, or one session's log (`-f` follows either).
    Logs {
        /// Keep printing what arrives.
        #[arg(short = 'f', long)]
        follow: bool,
        /// One session's `<data>/sessions/<id>/session.log` instead of the unit's journald log.
        #[arg(long, value_name = "ID")]
        session: Option<String>,
    },
    /// Remove the unit, the proxies and the machine's networks, keeping the data.
    Uninstall {
        /// Also remove the data root: the database, every session's log and `secrets/`.
        #[arg(long)]
        purge: bool,
        /// Override the refusal to purge while sessions are live. Only meaningful with `--purge`.
        #[arg(long, requires = "purge")]
        force: bool,
        /// Tear down this install tree instead of the system paths, as the invoking user (no sudo).
        #[arg(long, value_name = "DIR")]
        root: Option<PathBuf>,
    },
    /// Refuse new work and wait for running turns, over the local admin socket.
    ///
    /// One connection, one local unix socket, never the network: the machine answers this from
    /// `/run/holosmith/drain.sock` and nowhere else, and a request that reaches the control origin cannot make it
    /// happen. The exit code is 0 when the machine is quiet and 1 when the wait ran out with a turn still
    /// running — in which case the drain stays on rather than pretending it finished.
    Drain {
        /// How long to wait for the turns that are running (`10m`, `500ms`).
        #[arg(long, value_name = "DURATION", default_value = "10m", value_parser = parse_wait)]
        wait: std::time::Duration,
        /// Directory the admin socket lives in, instead of `/run/holosmith`.
        #[arg(long, value_name = "PATH")]
        admin_dir: Option<PathBuf>,
    },
    /// Manage the machines this hub forwards to.
    Hub {
        #[command(subcommand)]
        action: HubAction,
    },
    /// Build a project's image, the base image, or both images this binary belongs in, without waiting for a session
    /// to need them — or run one command in a project's image, in a session's shape.
    ///
    /// A project's sessions run `hs-<project>:<digest>`, a content address over its `docker/Dockerfile` and the base
    /// image's tag, and the first session that needs one builds it — under a lock, so two creates do not run one
    /// build. `build` is that build on its own: a fresh machine should not pay six minutes of it inside somebody's
    /// first turn, and `build --product` is the same verb for the two product images a machine runs. `run` is
    /// the same image with one command in it, so a project's CI can check the image its sessions will run.
    Image {
        #[command(subcommand)]
        action: ImageAction,
    },
    /// Add a repository to the projects the sessions are created against, or print the ones this machine has.
    ///
    /// A project is a repository directly inside the projects root, and the name a session asks for is its
    /// directory name: `add` derives that name from the URL it clones and prints it, so the printed word is
    /// exactly what the new-session form takes. What it cloned is put through the same refusals a create
    /// makes, and a clone one of them refuses is removed again, so the corrected URL can be added under the
    /// same name.
    Project {
        #[command(subcommand)]
        action: ProjectAction,
    },
}

/// What `hub` does: manage the registry it forwards with.
#[derive(Debug, Subcommand)]
pub enum HubAction {
    /// Manage this machine's host registry — the machines it forwards to — with the API's own checks.
    Host {
        #[command(subcommand)]
        action: HostAction,
    },
}

/// The registry's three commands. Each one is a call to **this machine's own** `POST`/`GET`/`DELETE /api/hosts`, so
/// the rules, their codes and their sentences are the route's and never a second copy of them.
#[derive(Debug, Subcommand)]
pub enum HostAction {
    /// Register one machine, or update the row it already has (a name is a row's identity).
    Add {
        /// The name the row takes: one path segment — lowercase letters, digits and `-`.
        name: String,
        /// The machine's control origin: `http(s)`, a MagicDNS name or an address in 100.64.0.0/10, and a port.
        url: String,
    },
    /// Print every row, by name.
    List,
    /// Forget one machine. A row that names this machine is refused while it has live sessions.
    Remove {
        /// The row's name.
        name: String,
        /// Remove the row even when it is this machine and it has live sessions (the API's `?force=true`).
        #[arg(long)]
        force: bool,
    },
}

/// What `image` does: build what a session's `docker run` would otherwise have to build itself.
#[derive(Debug, Subcommand)]
pub enum ImageAction {
    /// Build one project's image from its own recipe, the base image, or both product images for this binary.
    ///
    /// Nothing is rebuilt when the tag is already there: the tag is a digest over the recipe and the base image's
    /// tag, so "it exists" is the whole currency question. Re-running is therefore free, and `--force` is the one way
    /// to rebuild a tag the digest says is current — a recipe whose `COPY`'d file moved is stale with the same tag.
    ///
    /// The build has the internet, and the session it produces does not: the daemon builds on its own bridge, and
    /// the container joins an internal network. A recipe that runs `apt-get` works here and nowhere else.
    ///
    /// Exit 1 is a build that failed, with the tail of what the daemon said on stderr and the path of the whole log
    /// beside it. Exit 4 is a build whose pinned fetch did not answer — musl.cc unreachable while the image builds —
    /// which is this machine's network rather than the recipe, and the same code `scripts/deploy.sh`'s image phase
    /// forwards.
    Build {
        /// The project whose image to build. Absent with `--base` or `--product`.
        #[arg(
            value_name = "PROJECT",
            required_unless_present_any = ["base", "product"],
            conflicts_with_all = ["base", "product"]
        )]
        project: Option<String>,
        /// Build the base image instead — `holosmith-base:<version>`, from the recipe embedded in this binary.
        #[arg(long, conflicts_with = "product")]
        base: bool,
        /// Build both product images for this binary — `holosmith-proxy:<version>` and `holosmith-base:<version>` —
        /// and build nothing whose labels already say it is this binary's.
        ///
        /// The same read and the same build `scripts/deploy.sh`'s images phase and a promotion's image step share,
        /// so a script that has just put a new binary on a machine can make its images before anything starts.
        #[arg(long)]
        product: bool,
        /// Rebuild even when the tag is already there.
        ///
        /// A project's content address, the base image, or both product images with `--product`: those two tags are
        /// the version's rather than a digest, so a rebuild is what a label that disagrees with the bytes beside it
        /// needs, and the label read is exactly what a forced run does not do.
        #[arg(long)]
        force: bool,
    },
    /// Run one command in a project's image, in the shape a session's container has, and exit with its status.
    ///
    /// The shape is a session's: no network, a dropped capability set, no new privileges, this machine's three
    /// limits, the data root's owner as the user, and the project's checkout writable at `/work` (a `--work`
    /// directory overrides it). The image is the one the project's sessions run, and it is built first when the
    /// tag is not there — so a project's own CI can check that image without reproducing the flags by hand.
    ///
    /// The `docker run` line it used is printed on stderr, so the command's own stdout is the command's, and the
    /// exit status is the command's. Nothing is written: no session, no network, no event log.
    Run {
        /// The project whose image to run: a directory directly inside the projects root.
        #[arg(value_name = "PROJECT")]
        project: String,
        /// Run in this directory instead of the project's own checkout.
        #[arg(long, value_name = "DIR")]
        work: Option<PathBuf>,
        /// The command to run inside the container, after `--`.
        #[arg(last = true, num_args = 0.., value_name = "CMD")]
        command: Vec<String>,
    },
}

/// What `project` does: put a repository where the sessions can be created against it, or say which ones are
/// there.
#[derive(Debug, Subcommand)]
pub enum ProjectAction {
    /// Clone a repository into the projects root and print the name a session is created against.
    ///
    /// The name is the URL's last path segment, less a trailing `/` and a trailing `.git`, so it is the
    /// directory's name and not something to remember. It goes to stdout alone, which is what makes
    /// `name=$(holosmith project add <url>)` work; what the clone is doing goes to stderr.
    Add {
        /// The repository to clone: any address `git clone` accepts, a path or a URL.
        url: String,
    },
    /// Print every project's name, one per line.
    ///
    /// Only the directories a create would mount: one whose repository it would refuse (no `.git`, submodules,
    /// `extensions.worktreeConfig`) is not a project a session can run in, so it is not printed.
    List,
}

/// The proxies a container runs.
#[derive(Debug, Subcommand)]
pub enum ProxyAction {
    /// The egress proxy: the only route out of a session container.
    Egress {
        /// Address to listen on.
        #[arg(long, value_name = "ADDR")]
        listen: Option<String>,
        /// A domain a tunnel may target. Repeatable; absent means the config's `[egress] allow`.
        #[arg(long, value_name = "DOMAIN")]
        allow: Vec<String>,
    },
    /// The key proxy: validates a session's dummy key and swaps in the real provider key.
    Key {
        /// Address to listen on.
        #[arg(long, value_name = "ADDR")]
        listen: Option<String>,
        /// The key file. Absent means the config's `<data>/secrets/keys.toml`.
        #[arg(long, value_name = "PATH")]
        keys: Option<PathBuf>,
    },
    /// The MCP proxy: validates a session's dummy key and swaps in a tool's real key for the host it names.
    Mcp {
        /// Address to listen on.
        #[arg(long, value_name = "ADDR")]
        listen: Option<String>,
        /// The key file. Absent means the config's `<data>/secrets/keys.toml`.
        #[arg(long, value_name = "PATH")]
        keys: Option<PathBuf>,
    },
}

/// The container helpers.
#[derive(Debug, Subcommand)]
pub enum ContainerAction {
    /// Save the worktree's uncommitted work at `refs/holosmith/wip/<HS_SESSION_ID>`.
    Snapshot,
    /// Be pi, for the smoke run: replay the committed turn on stdin/stdout, or draw one line on a terminal.
    ///
    /// The smoke image's `/usr/local/bin/pi` is a two-line wrapper around this, so a session's container runs this
    /// binary under pi's own name and the launch line, the version check and the terminal are the real ones. Every
    /// argument after the subcommand is pi's and is **ignored** — `--approve`, `--model` and `--thinking` are the
    /// launch's, and a fake that refused them would be a fake nobody can start the way the build starts pi.
    /// `--terminal` is the one switch that is read: it is what the smoke image's wrapper passes to ask for the
    /// terminal behaviour rather than the replay, so the choice is the caller's and never the kernel's. `--version`
    /// answers the pinned version, which is what `agent::version_of` asks the image.
    FakePi {
        /// pi's own flags, accepted and ignored; `--version` is the one that is read.
        #[arg(
            trailing_var_arg = true,
            allow_hyphen_values = true,
            value_name = "PI_ARGS"
        )]
        pi_args: Vec<String>,
    },
}

/// The five key subcommands.
#[derive(Debug, Subcommand)]
pub enum KeyAction {
    /// Read one provider's or one tool's key from stdin and store it, mode 0600.
    ///
    /// A terminal is asked for the key and its echo is off, so Enter finishes it; a pipe is read to the end, which
    /// is the form a script and `printf '…' | holosmith key set <id>` use. A model provider's key is stored under
    /// `[providers]`, where the key proxy swaps it in; a tool's key under `[tools]`, where `key revoke` owns it.
    Set {
        /// The provider id (`opencode-go`, `anthropic`, …) or the tool id (`linear`).
        id: String,
    },
    /// Print the providers and tools that have a key. Never the values.
    List,
    /// Remove one model provider's key; a tool's is `key revoke`.
    Remove {
        /// The provider id (`opencode-go`, `anthropic`, …).
        provider: String,
    },
    /// Forget one tool's key. A tool with no key is not an error, so a second revoke exits 0.
    Revoke {
        /// The tool id (`linear`).
        tool: String,
    },
    /// Make the machine's Web Push key pair, once: `<data>/secrets/vapid.toml`, mode 0600.
    ///
    /// A pair that is already there and valid is left alone, byte for byte — regenerating it would stop every push
    /// subscription made against it — and a file that is there and is not a pair is refused rather than replaced.
    Vapid,
}

/// The four config subcommands.
#[derive(Debug, Subcommand)]
pub enum ConfigAction {
    /// Report every problem in the config file.
    Validate,
    /// Print the resolved config, defaults and all, as TOML.
    Show,
    /// Print one key's resolved value — defaults and the file's own lines together, as `show` resolves them.
    ///
    /// One value on stdout and nothing else, so `root=$(holosmith config get data_root)` works; a name the file
    /// may not hold is exit 2, which is what makes a mistyped name a mistake rather than an empty string.
    Get {
        /// The key's name, as `config show` writes it: `role`, `data_root`, `keep_releases`, `merge.targets`.
        key: String,
    },
    /// Open the config file in $VISUAL or $EDITOR, then validate what was saved.
    Edit,
}

/// `--wait 10m`: a span of time in the config file's own grammar (`10s`, `1500ms`, `2m`).
///
/// One parser for one idea. The config's [`crate::config::Duration`] already refuses a bare number (its unit
/// would be a guess) and a zero (a wait that waits for nothing is a mistake, not a value), and a second grammar
/// on the command line would be a second set of the same mistakes. `clap` turns the `Err` into a usage error
/// before anything is loaded, which is where a typo in a flag belongs.
fn parse_wait(text: &str) -> Result<std::time::Duration, String> {
    text.parse::<crate::config::Duration>()
        .map(std::time::Duration::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The command line one test typed, or clap's refusal as the sentence it would print.
    fn parsed(arguments: &[&str]) -> Result<Cmd, String> {
        Cli::try_parse_from(std::iter::once("holosmith").chain(arguments.iter().copied()))
            .map(|cli| cli.cmd)
            .map_err(|error| error.to_string())
    }

    /// One subject per `image build`: a project, `--base` or `--product`.
    ///
    /// The three are one question, and a call that named two of them would have to choose silently between a
    /// project's recipe, the base's and the pair an install needs — which is the reading this group refuses.
    #[test]
    fn image_build_names_exactly_one_subject() {
        for (arguments, subject) in [
            (vec!["image", "build", "app"], "project"),
            (vec!["image", "build", "--base"], "base"),
            (vec!["image", "build", "--product"], "product"),
        ] {
            assert!(
                parsed(&arguments).is_ok(),
                "`{subject}` alone was refused: {:?}",
                parsed(&arguments)
            );
        }
        // Neither: clap's own refusal, which has to name the argument that is missing.
        let neither = parsed(&["image", "build"]).expect_err("no subject was accepted");
        assert!(neither.contains("PROJECT"), "{neither}");
        for both in [
            vec!["image", "build", "app", "--base"],
            vec!["image", "build", "app", "--product"],
            vec!["image", "build", "--base", "--product"],
        ] {
            assert!(
                parsed(&both).is_err(),
                "two subjects were accepted together: {both:?}"
            );
        }
    }

    /// `--deploy` is a reading of `--quick`, which is already the default, so it implies it — and `--full` is the
    /// machine after a start, where a held port is the pass, so the two cannot be asked at once.
    #[test]
    fn doctor_takes_deploy_as_the_quick_lists_reading_and_never_with_full() {
        let Cmd::Doctor {
            quick,
            full,
            deploy,
            ..
        } = parsed(&["doctor", "--deploy"]).expect("`doctor --deploy` is a command")
        else {
            panic!("`doctor --deploy` did not parse as doctor");
        };
        assert!(deploy);
        // `--quick`'s own flag stays false: it is the default, and `--deploy` is what makes the default readable as
        // the install's list rather than the boot's.
        assert!(!quick && !full);
        assert!(parsed(&["doctor", "--quick", "--deploy"]).is_ok());
        assert!(parsed(&["doctor", "--full", "--deploy"]).is_err());
    }

    /// A wait is a window and the instant a process must have started after; `--since` alone has no window to be
    /// read in, so it is a usage error rather than a wait nobody asked for.
    #[test]
    fn status_waits_for_a_window_and_a_since_only_beside_one() {
        let Cmd::Status { wait, since } =
            parsed(&["status", "--wait", "30s", "--since", "1700000000"])
                .expect("a wait with a since is a command")
        else {
            panic!("`status --wait` did not parse as status");
        };
        assert_eq!(wait, Some(std::time::Duration::from_secs(30)));
        assert_eq!(since, Some(1_700_000_000));
        let Cmd::Status { wait, since } =
            parsed(&["status", "--wait", "2m"]).expect("a wait with no since is a command")
        else {
            panic!("`status --wait` did not parse as status");
        };
        assert_eq!(wait, Some(std::time::Duration::from_secs(120)));
        assert_eq!(since, None);
        assert!(parsed(&["status"]).is_ok());
        // A bare number has no unit, which is the config's own refusal of the same mistake.
        assert!(parsed(&["status", "--wait", "30"]).is_err());
        assert!(parsed(&["status", "--since", "1700000000"]).is_err());
    }

    /// The two new leaves are one name each, and `config get` takes the key a script would spell.
    #[test]
    fn the_leaves_take_their_own_arguments() {
        assert!(matches!(
            parsed(&["config", "get", "data_root"]),
            Ok(Cmd::Config {
                action: ConfigAction::Get { key }
            }) if key == "data_root"
        ));
        assert!(matches!(
            parsed(&["key", "vapid"]),
            Ok(Cmd::Key {
                action: KeyAction::Vapid
            })
        ));
        assert!(parsed(&["config", "get"]).is_err());
    }
}
