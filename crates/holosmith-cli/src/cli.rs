//! The command line. Phase 1 adds `doctor`, `key set` and the rest of `config`.

use std::ffi::OsString;
use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "holosmith", version, about = "Run Holosmith")]
pub struct Cli {
    /// Path to the config file (default: /var/lib/holosmith/config.toml).
    #[arg(long, global = true, value_name = "PATH")]
    pub config: Option<PathBuf>,

    #[command(subcommand)]
    pub cmd: Cmd,
}

#[derive(Debug, Subcommand)]
pub enum Cmd {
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
    /// Whether this deployed stack is fit to run sessions.
    Doctor {
        /// The environment checks, with no container or network probe.
        /// This is the default when neither flag is given.
        #[arg(long, conflicts_with = "full")]
        quick: bool,
        /// Everything `--quick` has, plus the network self-test, the proxies, the agent image's pi version and the
        /// controller's health.
        #[arg(long)]
        full: bool,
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
    /// Refuse new work and wait for running turns, over the local admin socket.
    ///
    /// One connection, one local unix socket, never the network: the machine answers this from
    /// `<data>/run/drain.sock` and nowhere else, and a request that reaches the control origin cannot make it
    /// happen. The exit code is 0 when the machine is quiet and 1 when the wait ran out with a turn still
    /// running — in which case the drain stays on rather than pretending it finished.
    Drain {
        /// How long to wait for the turns that are running (`10m`, `500ms`).
        #[arg(long, value_name = "DURATION", default_value = "10m", value_parser = parse_wait)]
        wait: std::time::Duration,
        /// Directory the admin socket lives in, instead of `/var/lib/holosmith/data/run`.
        #[arg(long, value_name = "PATH")]
        admin_dir: Option<PathBuf>,
    },
    /// Build a project's image or the session base image, without waiting for a session to need them — or run one
    /// command in a project's image, in a session's shape.
    ///
    /// A project's sessions run `hs-<project>:<digest>`, a content address over its `docker/Dockerfile` and the base
    /// image's tag, and the first session that needs one builds it — under a lock, so two creates do not run one
    /// build. `build` is that build on its own: a fresh machine should not pay six minutes of it inside somebody's
    /// first turn, and `build --base` builds the session base image. `run` is the same image with one command in it,
    /// so a project's CI can check the image its sessions will run.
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

/// What `image` does: build what a session's `docker run` would otherwise have to build itself.
#[derive(Debug, Subcommand)]
pub enum ImageAction {
    /// Build one project's image from its own recipe, or the session base image.
    ///
    /// Nothing is rebuilt when the tag is already there: the tag is a digest over the recipe and the base image's
    /// tag, so "it exists" is the whole currency question. Re-running is therefore free, and `--force` is the one way
    /// to rebuild a tag the digest says is current — a recipe whose `COPY`'d file moved is stale with the same tag.
    ///
    /// The build has the internet, and the session it produces does not: the daemon builds on its own bridge, and
    /// the container joins an internal network. A recipe that runs `apt-get` works here and nowhere else.
    ///
    /// Exit 1 is a build that failed, with the tail of what the daemon said on stderr and the path of the whole log
    /// beside it. Exit 4 is a build whose pinned fetch did not answer — the musl cross toolchain unreachable at
    /// `musl.cc`, or the base recipe's pi install unreachable at npm's registry, while the image builds — which is this
    /// machine's network rather than the recipe.
    Build {
        /// The project whose image to build. Absent with `--base`.
        #[arg(
            value_name = "PROJECT",
            required_unless_present_any = ["base"],
            conflicts_with = "base"
        )]
        project: Option<String>,
        /// Build the base image instead — `holosmith-base:<version>`, from the recipe embedded in this binary.
        #[arg(long)]
        base: bool,
        /// Rebuild even when the tag is already there.
        ///
        /// A project's content address, or the base image: the base tag is the version's rather than a digest, so a
        /// rebuild is what a label that disagrees with the bytes beside it needs.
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
    ///
    /// The clone is given its own `holosmith.toml` — the file that names the project's image recipe — and that file is
    /// committed, so the clone is **one commit ahead of its origin until you push it**. A clone that already carries
    /// one is left exactly as it is, and the line saying so goes to stderr.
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

/// The four session proxies a session's containers may reach, and the TLS proxy.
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
    /// The pinned-source proxy: the fixed pinned hosts an inner Docker daemon may reach.
    Pinned {
        /// Address to listen on.
        #[arg(long, value_name = "ADDR")]
        listen: Option<String>,
        /// A pinned host from `pins/pinned-hosts.txt` to narrow the allow-list to. Repeatable; absent means the fixed list.
        #[arg(long = "allow-host", value_name = "HOST")]
        allow_host: Vec<String>,
    },
    /// The TLS proxy: terminates HTTPS on the tailnet address and forwards to the controller's loopback `control_listen`.
    ///
    /// Binds the `tailscale0` IPv4 address on port 443 with an internal CA whose root is exposed at
    /// `<data_root>/tls/root.crt`; requires `control_origin` to be an `https://` origin on port 443.
    Tls,
}

/// The container helpers.
#[derive(Debug, Subcommand)]
pub enum ContainerAction {
    /// Be pi, for the smoke run: draw one line on a terminal.
    ///
    /// The smoke image's `/usr/local/bin/pi` is a two-line wrapper around this, so a session's container runs this
    /// binary under pi's own name and the launch line, the version check and the terminal are the real ones. Every
    /// argument after the subcommand is pi's and is **ignored** — `--approve`, `--continue`, `--model` and
    /// `--thinking` are the launch's, and a fake that refused them would be a fake nobody can start the way the
    /// build starts pi.
    /// `--terminal` is accepted and ignored like the rest: the fake always draws on its terminal, so the wrapper's
    /// word names the behaviour rather than selecting it. `--version` answers the pinned version, which is what
    /// `agent::version_of` asks the image.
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

/// The four key subcommands.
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
        /// The key's name, as `config show` writes it: `data_root`, `machine_name`, `merge.targets`.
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

    /// One subject per `image build`: a project or `--base`.
    ///
    /// The two are one question, and a call that named both would have to choose silently between a project's recipe
    /// and the base's — which is the reading this group refuses.
    #[test]
    fn image_build_names_exactly_one_subject() {
        for (arguments, subject) in [
            (vec!["image", "build", "app"], "project"),
            (vec!["image", "build", "--base"], "base"),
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
        let both = parsed(&["image", "build", "app", "--base"]);
        assert!(both.is_err(), "two subjects were accepted together");
        // `--product` was removed with the proxy product image.
        let product = parsed(&["image", "build", "--product"]).expect_err("--product was accepted");
        assert!(product.contains("--product"), "{product}");
    }

    /// `--quick` is the default and `--full` adds the deployed probes; the two cannot be asked at once. The removed
    /// `--deploy` and `--root` flags are refused.
    #[test]
    fn doctor_takes_quick_or_full_and_refuses_the_removed_flags() {
        assert!(matches!(
            parsed(&["doctor"]),
            Ok(Cmd::Doctor {
                quick: false,
                full: false
            })
        ));
        assert!(matches!(
            parsed(&["doctor", "--quick"]),
            Ok(Cmd::Doctor {
                quick: true,
                full: false
            })
        ));
        assert!(matches!(
            parsed(&["doctor", "--full"]),
            Ok(Cmd::Doctor {
                quick: false,
                full: true
            })
        ));
        assert!(parsed(&["doctor", "--quick", "--full"]).is_err());
        let deploy = parsed(&["doctor", "--deploy"]).expect_err("--deploy was accepted");
        assert!(deploy.contains("--deploy"), "{deploy}");
        let root = parsed(&["doctor", "--root", "/tmp"]).expect_err("--root was accepted");
        assert!(root.contains("--root"), "{root}");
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
        assert!(parsed(&["config", "get"]).is_err());
    }

    #[test]
    fn proxy_tls_takes_no_subject_or_listen_flag() {
        assert!(matches!(
            parsed(&["proxy", "tls"]),
            Ok(Cmd::Proxy {
                which: ProxyAction::Tls
            })
        ));
        assert!(parsed(&["proxy", "tls", "--listen", "0.0.0.0:443"]).is_err());
        assert!(parsed(&["proxy", "tls", "extra"]).is_err());
    }
}
