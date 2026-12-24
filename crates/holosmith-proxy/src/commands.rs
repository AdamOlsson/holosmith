//! `holosmith proxy egress|key|mcp|pinned|tls|dictation`: the four session proxies, the TLS proxy and the local
//! dictation service, each as a mode of this binary (spec item 2).
//!
//! A proxy is not a second program. The spec's "Internal subcommands, used inside containers" lists
//! `holosmith proxy egress` and `holosmith proxy key`, and one binary means a proxy container runs the same artifact
//! the server does — so there is nothing to build for it, nothing to keep in step, and one pinned-invariant fewer
//! (ADR-0045). `proxy mcp` is the third and the same argument (ADR-0099), and `proxy pinned` is the
//! fourth: its allow-list is the fixed `pins/pinned-hosts.txt`, so `--allow-host` can only narrow it. `proxy tls`
//! is the TLS proxy: it derives the tailnet HTTPS host and port from `control_origin`, binds and fails closed
//! on the tailnet interface, and execs Caddy (ADR-0213).
//!
//! The allow-list comes from `--allow`, one domain per flag, and from the config file's `[egress] allow` when
//! the flag is absent. The container the server starts passes the flags, because a container has no config
//! file; a host-side run reads the operator's own list, which is what makes the demo and a `doctor` check
//!  one command rather than two spellings of the same policy.
//!
//! The four session proxies never bind a privileged port: the container's listen address is `0.0.0.0:3128`
//! because that is what [`crate::egress::DEFAULT_LISTEN`] says and what `HTTPS_PROXY` names, and a host-side run is
//! told where to listen. The two keyed proxies are the same shape over one key store: `0.0.0.0:8080` for the key
//! proxy ([`crate::keyproxy::DEFAULT_LISTEN`]) and `0.0.0.0:8090` for the MCP proxy
//! ([`crate::mcpproxy::DEFAULT_LISTEN`]), with `--keys` naming the store instead of `--allow` naming a list. The
//! TLS proxy is the one mode that binds port 443, on the tailnet IPv4 address only. The dictation mode is the
//! local loopback-published HTTP service on 8091 and its whisper.cpp worker, not a session proxy: it joins no
//! `egress` network and fails closed when the model or configured GPU backend is unusable.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use tokio::net::TcpListener;

use crate::config::{Config, LoadError};
use crate::egress::{self, Rules};
use crate::key::Store;
use crate::logging;

/// The two signals that ask a proxy process to stop.
pub(crate) struct StopSignal {
    terminate: tokio::signal::unix::Signal,
    interrupt: tokio::signal::unix::Signal,
}

impl StopSignal {
    pub(crate) fn install() -> std::io::Result<Self> {
        use tokio::signal::unix::{SignalKind, signal};

        Ok(Self {
            terminate: signal(SignalKind::terminate())?,
            interrupt: signal(SignalKind::interrupt())?,
        })
    }

    pub(crate) async fn recv(mut self) {
        tokio::select! {
            _ = self.terminate.recv() => {}
            _ = self.interrupt.recv() => {}
        }
    }
}

/// What the command line asked for.
#[derive(Debug, Clone)]
pub struct ProxyArgs {
    /// Where to listen; `None` is [`egress::DEFAULT_LISTEN`].
    pub listen: Option<String>,
    /// The allowed domains. Empty means "read `[egress] allow` from the config file".
    pub allow: Vec<String>,
    /// The config file, for the allow-list fallback.
    pub config: Option<PathBuf>,
}

/// What `holosmith proxy key` and `holosmith proxy mcp` take: both key-swapping proxies read one key store and are
/// told where to listen, so the flags have one spelling.
#[derive(Debug, Clone)]
pub struct KeyedProxyArgs {
    pub listen: Option<String>,
    pub keys: Option<PathBuf>,
    pub config: Option<PathBuf>,
}

/// Which key-swapping proxy this run is.
///
/// The two differ in three values and nothing else: the address they listen on by default, the target their lines go
/// to, and the words a refusal carries. The rest — read the key file's path from `--keys` or the config, prepare a
/// store that is not there, bind, and stop on a signal — is one path, because a second copy of it is a second place a
/// proxy could start without the key file it needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Which {
    Key,
    Mcp,
}

impl Which {
    /// The words a refusal carries and a log message names: `proxy key` / `proxy mcp`.
    fn command(self) -> &'static str {
        match self {
            Self::Key => "proxy key",
            Self::Mcp => "proxy mcp",
        }
    }

    fn default_listen(self) -> &'static str {
        match self {
            Self::Key => crate::keyproxy::DEFAULT_LISTEN,
            Self::Mcp => crate::mcpproxy::DEFAULT_LISTEN,
        }
    }

    /// The one `info` line a start prints, once the listener is bound. Two arms rather than a target and a message
    /// because `tracing`'s `target` is a constant: the target is the module an operator greps for, so it cannot be a
    /// value chosen at run time.
    fn log_listening(self, bound: SocketAddr, keys: &std::path::Path) {
        match self {
            Self::Key => tracing::info!(
                target: "holosmith::keyproxy",
                listen = %bound,
                keys = %keys.display(),
                "the key proxy is listening"
            ),
            Self::Mcp => tracing::info!(
                target: "holosmith::mcpproxy",
                listen = %bound,
                keys = %keys.display(),
                "the MCP proxy is listening"
            ),
        }
    }

    /// The one `info` line a stop prints.
    fn log_stopping(self) {
        match self {
            Self::Key => {
                tracing::info!(target: "holosmith::keyproxy", "the key proxy was asked to stop")
            }
            Self::Mcp => {
                tracing::info!(target: "holosmith::mcpproxy", "the MCP proxy was asked to stop")
            }
        }
    }
}

/// `holosmith proxy key`: the key proxy, as a mode of this binary.
pub fn run_key(args: KeyedProxyArgs) -> ExitCode {
    run_keyed(Which::Key, args)
}

/// `holosmith proxy mcp`: the MCP proxy, as a mode of this binary.
pub fn run_mcp(args: KeyedProxyArgs) -> ExitCode {
    run_keyed(Which::Mcp, args)
}

/// What `holosmith proxy tls` takes: only the machine config it reads.
#[derive(Debug, Clone)]
pub struct TlsArgs {
    pub config: Option<PathBuf>,
}

/// `holosmith proxy tls`: the TLS proxy, as a mode of this binary.
pub fn run_tls(args: TlsArgs) -> ExitCode {
    crate::tls::run(args.config)
}

/// What `holosmith proxy dictation` takes: the machine config and optional listen address.
#[derive(Debug, Clone)]
pub struct DictationArgs {
    pub listen: Option<String>,
    pub config: Option<PathBuf>,
}

/// `holosmith proxy dictation`: the dictation service runtime, as a mode of this binary.
pub fn run_dictation(args: DictationArgs) -> ExitCode {
    crate::dictation::run(args.config, args.listen)
}

fn run_keyed(which: Which, args: KeyedProxyArgs) -> ExitCode {
    logging::init();
    let command = which.command();
    let listen = args
        .listen
        .clone()
        .unwrap_or_else(|| which.default_listen().to_string());
    let address: SocketAddr = match listen.parse() {
        Ok(address) => address,
        Err(error) => {
            eprintln!("holosmith: {command}: {listen} is not an address to listen on: {error}");
            return ExitCode::FAILURE;
        }
    };
    let path = match args.keys {
        Some(path) => path,
        None => match Config::load(args.config.clone()) {
            Ok(loaded) => loaded.config.secrets_path(),
            Err(LoadError::Invalid(problems)) => {
                eprint!("{problems}");
                return ExitCode::FAILURE;
            }
            Err(error) => {
                eprintln!(
                    "holosmith: {command}: no --keys was given and the config could not be read: {error}"
                );
                return ExitCode::FAILURE;
            }
        },
    };
    let store = std::sync::Arc::new(Store::new(path));
    // A container gets the file as a read-only mount, so its parent is not a directory it may chmod. Only a
    // host-side run (no file yet, or the proxy's own first start) creates and seals it.
    if !store.path().is_file()
        && let Err(error) = store.ensure_file()
    {
        eprintln!("holosmith: {command}: the key store could not be prepared: {error}");
        return ExitCode::FAILURE;
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("holosmith: {command}: cannot start a runtime: {error}");
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(async move {
        let listener = match TcpListener::bind(address).await {
            Ok(listener) => listener,
            Err(error) => {
                eprintln!("holosmith: {command}: cannot listen on {address}: {error}");
                return ExitCode::FAILURE;
            }
        };
        let bound = listener.local_addr().unwrap_or(address);
        which.log_listening(bound, store.path());
        let stop = match StopSignal::install() {
            Ok(stop) => stop,
            Err(error) => {
                eprintln!("holosmith: {command}: cannot install the signal handler: {error}");
                return ExitCode::FAILURE;
            }
        };
        match which {
            Which::Key => tokio::select! {
                _ = crate::keyproxy::serve(listener, store) => {}
                _ = stop.recv() => which.log_stopping(),
            },
            Which::Mcp => tokio::select! {
                _ = crate::mcpproxy::serve(listener, store) => {}
                _ = stop.recv() => which.log_stopping(),
            },
        }
        ExitCode::SUCCESS
    })
}

/// What `holosmith proxy pinned` takes: where to listen and the optional host subset (`--allow-host`).
#[derive(Debug, Clone)]
pub struct PinnedArgs {
    pub listen: Option<String>,
    pub allow: Vec<String>,
}

/// Resolve `--allow-host` against the fixed pinned list: absent means all pins, and any requested host must itself be
/// one of them, so the flag can narrow the fixed allow-list but never add a host.
fn pinned_allow_list(requested: &[String]) -> Result<Vec<String>, String> {
    let pinned = holosmith_core::pins::pinned_hosts();
    if requested.is_empty() {
        return Ok(pinned.iter().map(|host| (*host).to_string()).collect());
    }
    let mut allow = Vec::with_capacity(requested.len());
    for host in requested {
        if let Some(problem) = holosmith_core::pins::pinned_host_problem(host) {
            return Err(problem);
        }
        if !pinned.contains(&host.as_str()) {
            return Err(format!(
                "{host} is not on the fixed pinned-source allow-list (pins/pinned-hosts.txt); --allow-host can only narrow the fixed pins"
            ));
        }
        if !allow.contains(host) {
            allow.push(host.clone());
        }
    }
    Ok(allow)
}

/// `holosmith proxy pinned`: the fixed pinned-source proxy, as a mode of this binary.
pub fn run_pinned(args: PinnedArgs) -> ExitCode {
    logging::init();
    let listen = args
        .listen
        .clone()
        .unwrap_or_else(|| crate::pinned::DEFAULT_LISTEN.to_string());
    let address: SocketAddr = match listen.parse() {
        Ok(address) => address,
        Err(error) => {
            eprintln!("holosmith: proxy pinned: {listen} is not an address to listen on: {error}");
            return ExitCode::FAILURE;
        }
    };
    let allow = match pinned_allow_list(&args.allow) {
        Ok(allow) => allow,
        Err(problem) => {
            eprintln!("holosmith: proxy pinned: --allow-host: {problem}");
            return ExitCode::FAILURE;
        }
    };
    let proxy = crate::pinned::PinnedProxy::new(address, crate::pinned::Rules::new(allow));
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("holosmith: proxy pinned: cannot start a runtime: {error}");
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(async move {
        let listener = match proxy.bind().await {
            Ok(listener) => listener,
            Err(error) => {
                eprintln!("holosmith: proxy pinned: cannot listen on {address}: {error}");
                return ExitCode::FAILURE;
            }
        };
        let stop = match StopSignal::install() {
            Ok(stop) => stop,
            Err(error) => {
                eprintln!("holosmith: proxy pinned: cannot install the signal handler: {error}");
                return ExitCode::FAILURE;
            }
        };
        tokio::select! {
            _ = crate::pinned::serve(listener, Arc::new(proxy.rules)) => {}
            _ = stop.recv() => {
                tracing::info!(
                    target: "holosmith::pinned",
                    "the pinned proxy was asked to stop"
                );
            }
        }
        ExitCode::SUCCESS
    })
}

pub fn run(args: ProxyArgs) -> ExitCode {
    logging::init();
    let listen = args
        .listen
        .clone()
        .unwrap_or_else(|| egress::DEFAULT_LISTEN.to_string());
    let address: SocketAddr = match listen.parse() {
        Ok(address) => address,
        Err(error) => {
            eprintln!("holosmith: proxy egress: {listen} is not an address to listen on: {error}");
            return ExitCode::FAILURE;
        }
    };
    let allow = if args.allow.is_empty() {
        match Config::load(args.config.clone()) {
            Ok(loaded) => loaded.config.egress.allow.clone(),
            Err(LoadError::Invalid(problems)) => {
                eprint!("{problems}");
                return ExitCode::FAILURE;
            }
            Err(error) => {
                eprintln!(
                    "holosmith: proxy egress: no --allow was given and the config could not be read: {error}"
                );
                return ExitCode::FAILURE;
            }
        }
    } else {
        args.allow.clone()
    };
    let rules = Arc::new(Rules::new(allow));
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("holosmith: proxy egress: cannot start a runtime: {error}");
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(async move {
        let listener = match TcpListener::bind(address).await {
            Ok(listener) => listener,
            Err(error) => {
                eprintln!("holosmith: proxy egress: cannot listen on {address}: {error}");
                return ExitCode::FAILURE;
            }
        };
        let bound = listener.local_addr().unwrap_or(address);
        tracing::info!(
            target: "holosmith::egress",
            listen = %bound,
            allow = rules.allow().len(),
            "the egress proxy is listening"
        );
        // The two signals a container runtime stops this process with. A proxy has nothing to drain — a tunnel
        // in flight is the client's, not this process's — so the signal ends the loop and the process.
        let stop = match StopSignal::install() {
            Ok(stop) => stop,
            Err(error) => {
                eprintln!("holosmith: proxy egress: cannot install the signal handler: {error}");
                return ExitCode::FAILURE;
            }
        };
        tokio::select! {
            _ = egress::serve(listener, rules) => {}
            _ = stop.recv() => {
                tracing::info!(
                    target: "holosmith::egress",
                    "the egress proxy was asked to stop"
                );
            }
        }
        ExitCode::SUCCESS
    })
}

#[cfg(test)]
mod tests {
    use super::pinned_allow_list;

    #[test]
    fn allow_host_can_only_narrow_the_fixed_pins() {
        let all = pinned_allow_list(&[]).expect("the fixed pins are the default");
        assert_eq!(all.len(), holosmith_core::pins::pinned_hosts().len());

        let one = vec!["deb.debian.org".to_string()];
        assert_eq!(
            pinned_allow_list(&one).expect("a pinned host narrows the list"),
            one
        );

        for requested in [
            vec!["localhost".to_string()],
            vec!["deb.debian.org".to_string(), "example.com".to_string()],
        ] {
            let problem = pinned_allow_list(&requested)
                .expect_err("no host outside pins/pinned-hosts.txt may be allowed");
            assert!(
                problem.contains("fixed pinned-source allow-list"),
                "{problem}"
            );
        }
    }
}
