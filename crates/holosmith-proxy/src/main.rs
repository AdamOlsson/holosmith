//! The proxy role's binary: run the egress, key, MCP, pinned-source or TLS proxy, or the local dictation
//! service, in the foreground.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

use holosmith_core::identity;
use holosmith_proxy::commands::{self, KeyedProxyArgs, ProxyArgs};

#[derive(Debug, Parser)]
#[command(name = "holosmith-proxy", about = "Run a Holosmith proxy")]
struct Cli {
    /// Path to the config file (default: /var/lib/holosmith/config.toml).
    #[arg(long, global = true, value_name = "PATH")]
    config: Option<PathBuf>,

    #[command(subcommand)]
    which: Which,
}

#[derive(Debug, Subcommand)]
enum Which {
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
    /// The MCP proxy: validates a session's dummy key and swaps in a tool's real key.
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
    /// The TLS proxy: HTTPS on the tailnet address, forwarding to the controller's loopback `control_listen`.
    Tls,
    /// The dictation service: fixed HTTP status/inference on 8091 and its local whisper.cpp worker.
    Dictation {
        /// Address to listen on (the Compose service uses the fixed default 0.0.0.0:8091).
        #[arg(long, value_name = "ADDR")]
        listen: Option<String>,
    },
}

fn main() -> ExitCode {
    if let Some(refusal) = identity::root_gate("holosmith-proxy") {
        eprintln!("{refusal}");
        return ExitCode::FAILURE;
    }
    let cli = Cli::parse();
    match cli.which {
        Which::Egress { listen, allow } => commands::run(ProxyArgs {
            listen,
            allow,
            config: cli.config,
        }),
        Which::Key { listen, keys } => commands::run_key(KeyedProxyArgs {
            listen,
            keys,
            config: cli.config,
        }),
        Which::Mcp { listen, keys } => commands::run_mcp(KeyedProxyArgs {
            listen,
            keys,
            config: cli.config,
        }),
        Which::Pinned { listen, allow_host } => commands::run_pinned(commands::PinnedArgs {
            listen,
            allow: allow_host,
        }),
        Which::Tls => commands::run_tls(commands::TlsArgs { config: cli.config }),
        Which::Dictation { listen } => commands::run_dictation(commands::DictationArgs {
            listen,
            config: cli.config,
        }),
    }
}
