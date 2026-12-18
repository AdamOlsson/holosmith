//! `holosmith proxy pinned`: the narrow pinned-source proxy an inner Docker daemon reaches pinned inputs through.
//!
//! A Sysbox session's `agents_<id>` network is `--internal`, so the inner `dockerd` has no route out. This proxy is
//! the one container joined to that network whose destinations are a fixed allow-list of pinned source hosts from
//! `pins/pinned-hosts.txt`: the Debian/Alpine/Docker apt mirrors, the npm registry, musl.cc, rust/crates pins and the
//! pinned OCI registry hosts. It is not the egress proxy: no project file and no request can add a host, it supports
//! only the two HTTP proxy forms the package managers and daemon use (`CONNECT host:443` for TLS and
//! `GET http://host/path` for plain `apt`), and every resolved address is checked against the machine's private
//! ranges even when its name is listed.
//!
//! **The policy is pure.** [`Rules::decide`] and [`check_addresses`] read values and need no socket; [`Network`] is
//! the adapter seam with one real DNS/dial implementation ([`HostNetwork`]) and a fake resolver for local stand-in
//! HTTP and CONNECT servers. [`handle_with`] moves bytes through that seam, and [`serve`] is the forever loop.

use std::fmt;
use std::future::Future;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};

use crate::egress::{self, Request, address_problem};
use crate::relay::{self, Head};
use crate::tunnel;

/// Where the pinned proxy listens unless `--listen` says otherwise.
pub const DEFAULT_LISTEN: &str = "0.0.0.0:3129";

/// The port the pinned proxy listens on inside a session network.
pub const PORT: u16 = crate::container::PINNED_PROXY_PORT;

/// The TLS port a `CONNECT` tunnel may target.
pub const TLS_PORT: u16 = 443;

/// The plain HTTP port an absolute-form request may target.
pub const HTTP_PORT: u16 = 80;

/// How long a lookup or connection attempt may take.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The machine's pinned-source proxy container name.
pub const PINNED_PROXY_NAME: &str = crate::container::PINNED_PROXY_NAME;

/// The fixed network alias a session resolves the pinned-source proxy by.
pub const PINNED_PROXY_ALIAS: &str = crate::container::PINNED_PROXY_ALIAS;

/// Why a request is refused by the pinned-source policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The request head is not a form this proxy serves.
    Malformed { target: String },
    /// Plain HTTP uses only `http://` absolute targets; HTTPS is a `CONNECT` tunnel.
    NotHttp { target: String },
    /// A `CONNECT` target was not port 443.
    NotTls { host: String, port: u16 },
    /// The target host is not on the fixed allow-list.
    NotListed { host: String },
    /// A listed name resolved into the machine (loopback, private, link-local or unspecified).
    Inside {
        host: String,
        address: IpAddr,
        range: &'static str,
    },
    /// The name did not resolve, or nothing answered.
    Unreachable { host: String, detail: String },
}

impl Refusal {
    /// HTTP status the proxy answers with.
    pub fn status(&self) -> u16 {
        match self {
            Self::Malformed { .. } => 400,
            Self::NotHttp { .. }
            | Self::NotTls { .. }
            | Self::NotListed { .. }
            | Self::Inside { .. } => 403,
            Self::Unreachable { .. } => 502,
        }
    }

    /// The word the proxy log carries.
    pub fn word(&self) -> &'static str {
        match self {
            Self::Malformed { .. } => "malformed",
            Self::NotHttp { .. } => "not-http",
            Self::NotTls { .. } => "not-443",
            Self::NotListed { .. } => "not-listed",
            Self::Inside { .. } => "inside",
            Self::Unreachable { .. } => "unreachable",
        }
    }

    /// The host the log line names, when there is one.
    pub fn host(&self) -> &str {
        match self {
            Self::Malformed { .. } | Self::NotHttp { .. } => "-",
            Self::NotTls { host, .. }
            | Self::NotListed { host }
            | Self::Inside { host, .. }
            | Self::Unreachable { host, .. } => host,
        }
    }

    /// The sentence the caller reads.
    pub fn sentence(&self) -> String {
        match self {
            Self::Malformed { target } => {
                format!(
                    "{target:?} is not a pinned-source proxy request: send CONNECT host:443 or GET http://host/path"
                )
            }
            Self::NotHttp { target } => {
                format!("{target:?} is not an absolute http:// target: HTTPS uses CONNECT host:443")
            }
            Self::NotTls { host, port } => {
                format!("{host}:{port} is not port {TLS_PORT}: CONNECT tunnels only HTTPS")
            }
            Self::NotListed { host } => format!(
                "{host} is not on this machine's pinned-source allow-list; the proxy reaches only the fixed pinned sources"
            ),
            Self::Inside { address, range, .. } => format!(
                "{address} is {range}: this proxy never dials into the machine, whatever the allow-list says"
            ),
            Self::Unreachable { host, detail } => format!("{host} could not be reached: {detail}"),
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.sentence())
    }
}

/// What a request is allowed to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// A `CONNECT host:443` tunnel.
    Tunnel { host: String, port: u16 },
    /// A plain `http://host/path` request to be forwarded as origin-form HTTP.
    Forward {
        host: String,
        port: u16,
        target: String,
    },
}

impl Action {
    pub fn host(&self) -> &str {
        match self {
            Self::Tunnel { host, .. } | Self::Forward { host, .. } => host,
        }
    }
}

/// The pure destination policy: exact host allow-list and the two supported proxy forms.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rules {
    allow: Vec<String>,
}

impl Rules {
    /// Rules from a host list, canonicalised (lowercase, no root dot) and deduplicated in order.
    pub fn new<I, S>(allow: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut entries: Vec<String> = Vec::new();
        for entry in allow {
            let host = canonical(entry.as_ref());
            if !host.is_empty() && !entries.contains(&host) {
                entries.push(host);
            }
        }
        Self { allow: entries }
    }

    /// The fixed pinned-source list from `pins/pinned-hosts.txt`.
    pub fn pinned() -> Self {
        Self::new(holosmith_core::pins::pinned_hosts())
    }

    /// The allow-list as normalised hosts.
    pub fn allow(&self) -> &[String] {
        &self.allow
    }

    /// Exact-host match; no suffix or wildcard rule.
    pub fn permits(&self, host: &str) -> bool {
        self.allow.contains(&canonical(host))
    }

    /// Decide what a parsed request asks for, before any name is resolved.
    pub fn decide(&self, request: &Request) -> Result<Action, Refusal> {
        if request.method == "CONNECT" {
            let Some((host, port)) = parse_host_port(&request.target, None) else {
                return Err(Refusal::Malformed {
                    target: request.target.clone(),
                });
            };
            if port != TLS_PORT {
                return Err(Refusal::NotTls { host, port });
            }
            if !self.permits(&host) {
                return Err(Refusal::NotListed { host });
            }
            return Ok(Action::Tunnel { host, port });
        }
        if request.method != "GET" {
            return Err(Refusal::Malformed {
                target: request.target.clone(),
            });
        }
        if request.target.contains(['\r', '\n', ' ', '\t', '#']) {
            return Err(Refusal::Malformed {
                target: request.target.clone(),
            });
        }
        let Some(rest) = request.target.strip_prefix("http://") else {
            return if request.target.starts_with("https://") {
                Err(Refusal::NotHttp {
                    target: request.target.clone(),
                })
            } else {
                Err(Refusal::Malformed {
                    target: request.target.clone(),
                })
            };
        };
        let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
        let authority = &rest[..authority_end];
        if authority.contains('@') {
            return Err(Refusal::Malformed {
                target: request.target.clone(),
            });
        }
        let Some((host, port)) = parse_host_port(authority, Some(HTTP_PORT)) else {
            return Err(Refusal::Malformed {
                target: request.target.clone(),
            });
        };
        if port != HTTP_PORT {
            return Err(Refusal::NotHttp {
                target: request.target.clone(),
            });
        }
        if !self.permits(&host) {
            return Err(Refusal::NotListed { host });
        }
        let tail = &rest[authority_end..];
        let target = if tail.is_empty() {
            "/".to_string()
        } else if tail.starts_with('?') {
            format!("/{tail}")
        } else {
            tail.to_string()
        };
        Ok(Action::Forward { host, port, target })
    }
}

/// A name as the allow-list and the log spell it: lowercase, no trailing root dot.
fn canonical(host: &str) -> String {
    host.trim().trim_end_matches('.').to_ascii_lowercase()
}

/// Parse `host[:port]` (or a bracketed IPv6 literal), requiring a port when `default_port` is `None`.
fn parse_host_port(authority: &str, default_port: Option<u16>) -> Option<(String, u16)> {
    if authority.is_empty()
        || authority
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte == b' ' || byte == b'/' || byte == b'?')
    {
        return None;
    }
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let (inside, after) = rest.split_once(']')?;
        let host = inside.parse::<std::net::Ipv6Addr>().ok()?;
        let port = match after {
            "" => default_port?,
            after => after.strip_prefix(':')?.parse::<u16>().ok()?,
        };
        (host.to_string(), port)
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) if !host.contains(':') => {
                (host.to_string(), port.parse::<u16>().ok()?)
            }
            Some(_) => return None,
            None => (authority.to_string(), default_port?),
        }
    };
    let host = canonical(&host);
    if host.is_empty() || host.starts_with('-') || host.contains('@') {
        return None;
    }
    Some((host, port))
}

/// Check every address a name resolved to; one private address refuses the whole name.
pub fn check_addresses(host: &str, addresses: &[SocketAddr]) -> Result<(), Refusal> {
    if addresses.is_empty() {
        return Err(Refusal::Unreachable {
            host: host.to_string(),
            detail: "it resolved to no address".to_string(),
        });
    }
    for address in addresses {
        if let Some(range) = address_problem(address.ip()) {
            return Err(Refusal::Inside {
                host: host.to_string(),
                address: address.ip(),
                range,
            });
        }
    }
    Ok(())
}

/// The transport seam: resolve a host to checked addresses and dial one.
///
/// The real adapter resolves, refuses every private address and connects boundedly; tests supply a fake adapter that
/// maps a permitted name to a local stand-in HTTP/CONNECT server.
pub trait Network: Send + Sync {
    fn resolve<'a>(
        &'a self,
        host: &'a str,
        port: u16,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<SocketAddr>, Refusal>> + Send + 'a>>;

    fn connect<'a>(
        &'a self,
        addresses: &'a [SocketAddr],
    ) -> Pin<Box<dyn Future<Output = Result<TcpStream, String>> + Send + 'a>>;
}

/// The real DNS and TCP adapter.
#[derive(Debug, Clone, Copy, Default)]
pub struct HostNetwork;

impl Network for HostNetwork {
    fn resolve<'a>(
        &'a self,
        host: &'a str,
        port: u16,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<SocketAddr>, Refusal>> + Send + 'a>> {
        Box::pin(async move {
            let name = host.to_string();
            let lookup = tokio::task::spawn_blocking(move || {
                (name.as_str(), port)
                    .to_socket_addrs()
                    .map(|addresses| addresses.collect::<Vec<_>>())
            });
            let result = tokio::time::timeout(CONNECT_TIMEOUT, lookup).await;
            let addresses = match result {
                Ok(Ok(Ok(addresses))) => addresses,
                Ok(Ok(Err(error))) => {
                    return Err(Refusal::Unreachable {
                        host: host.to_string(),
                        detail: error.to_string(),
                    });
                }
                Ok(Err(error)) => {
                    return Err(Refusal::Unreachable {
                        host: host.to_string(),
                        detail: format!("the lookup did not finish ({error})"),
                    });
                }
                Err(_) => {
                    return Err(Refusal::Unreachable {
                        host: host.to_string(),
                        detail: format!(
                            "the name did not resolve within {} seconds",
                            CONNECT_TIMEOUT.as_secs()
                        ),
                    });
                }
            };
            check_addresses(host, &addresses)?;
            Ok(addresses)
        })
    }

    fn connect<'a>(
        &'a self,
        addresses: &'a [SocketAddr],
    ) -> Pin<Box<dyn Future<Output = Result<TcpStream, String>> + Send + 'a>> {
        Box::pin(async move {
            let candidates: Vec<SocketAddr> = addresses.to_vec();
            if candidates.is_empty() {
                return Err("it resolved to no address".to_string());
            }
            let (sender, mut receiver) = tokio::sync::mpsc::channel(candidates.len());
            for address in candidates {
                let sender = sender.clone();
                tokio::spawn(async move {
                    let result =
                        match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(address))
                            .await
                        {
                            Ok(Ok(stream)) => Ok(stream),
                            Ok(Err(error)) => Err(error.to_string()),
                            Err(_) => Err(format!("the connect to {address} timed out")),
                        };
                    let _ = sender.send(result).await;
                });
            }
            drop(sender);
            let mut last = "it resolved to no address".to_string();
            while let Some(result) = receiver.recv().await {
                match result {
                    Ok(stream) => return Ok(stream),
                    Err(error) => last = error,
                }
            }
            Err(last)
        })
    }
}

/// One answered request, as the log line renders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub session: String,
    pub host: String,
    pub status: &'static str,
    pub up: u64,
    pub down: u64,
}

impl Record {
    fn refused(session: &str, host: &str, status: &'static str) -> Self {
        Self {
            session: session.to_string(),
            host: host.to_string(),
            status,
            up: 0,
            down: 0,
        }
    }

    pub fn log(&self) {
        tracing::info!(
            target: "holosmith::pinned",
            session = %self.session,
            host = %self.host,
            status = %self.status,
            bytes_up = self.up,
            bytes_down = self.down,
            "the pinned proxy answered a request"
        );
    }
}

/// The pinned proxy process: one listener and the fixed rules it serves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedProxy {
    pub listen: SocketAddr,
    pub rules: Rules,
}

impl PinnedProxy {
    pub fn new(listen: SocketAddr, rules: Rules) -> Self {
        Self { listen, rules }
    }

    /// The fixed pinned-source rules from `pins/pinned-hosts.txt`.
    pub fn from_pins(listen: SocketAddr) -> Self {
        Self::new(listen, Rules::pinned())
    }

    /// Bind this proxy's listener, logging its bound address and allow-list count.
    pub async fn bind(&self) -> std::io::Result<TcpListener> {
        let listener = TcpListener::bind(self.listen).await?;
        let bound = listener.local_addr().unwrap_or(self.listen);
        tracing::info!(
            target: "holosmith::pinned",
            listen = %bound,
            allow = self.rules.allow().len(),
            "the pinned proxy is listening"
        );
        Ok(listener)
    }

    /// Bind and serve forever.
    pub async fn run(self) -> std::io::Result<()> {
        let listener = self.bind().await?;
        serve(listener, Arc::new(self.rules)).await;
        Ok(())
    }
}

/// Serve forever over the real network adapter.
pub async fn serve(listener: TcpListener, rules: Arc<Rules>) {
    serve_with(listener, rules, Arc::new(HostNetwork)).await;
}

/// Serve forever over an injected network adapter.
pub async fn serve_with(listener: TcpListener, rules: Arc<Rules>, network: Arc<dyn Network>) {
    let mut failures: u32 = 0;
    loop {
        match listener.accept().await {
            Ok((stream, _peer)) => {
                failures = 0;
                let rules = Arc::clone(&rules);
                let network = Arc::clone(&network);
                tokio::spawn(async move {
                    handle_with(stream, &rules, network.as_ref()).await;
                });
            }
            Err(error) => {
                failures = failures.saturating_add(1);
                let pause =
                    (Duration::from_millis(100) * failures.min(60)).min(Duration::from_secs(5));
                tracing::warn!(
                    target: "holosmith::pinned",
                    %error,
                    failures,
                    pause_ms = pause.as_millis(),
                    "the pinned proxy could not accept a connection"
                );
                tokio::time::sleep(pause).await;
            }
        }
    }
}

/// Handle one connection over the real DNS/TCP adapter.
pub async fn handle(stream: TcpStream, rules: &Rules) {
    let network = HostNetwork;
    handle_with(stream, rules, &network).await;
}

/// Handle one connection: read the head, apply the policy, resolve and forward or tunnel.
pub async fn handle_with(mut stream: TcpStream, rules: &Rules, network: &dyn Network) {
    let Some((head_text, leftover)) = relay::read_head(&mut stream).await else {
        let _ = respond(&mut stream, 400, "the request head is not HTTP/1.1").await;
        return;
    };
    let Some(request) = Request::parse(&head_text) else {
        let _ = respond(&mut stream, 400, "the request head is not HTTP/1.1").await;
        return;
    };
    let session = request
        .session
        .clone()
        .unwrap_or_else(|| egress::UNATTRIBUTED.to_string());
    let action = match rules.decide(&request) {
        Ok(action) => action,
        Err(refusal) => {
            let _ = respond(&mut stream, refusal.status(), &refusal.sentence()).await;
            Record::refused(&session, refusal.host(), refusal.word()).log();
            return;
        }
    };
    let host = action.host().to_string();
    let addresses = match network.resolve(&host, port_of(&action)).await {
        Ok(addresses) => addresses,
        Err(refusal) => {
            let status = refusal.status();
            let word = refusal.word();
            let _ = respond(&mut stream, status, &refusal.sentence()).await;
            Record::refused(&session, &host, word).log();
            return;
        }
    };
    let upstream = match network.connect(&addresses).await {
        Ok(upstream) => upstream,
        Err(detail) => {
            let refusal = Refusal::Unreachable {
                host: host.clone(),
                detail,
            };
            let _ = respond(&mut stream, refusal.status(), &refusal.sentence()).await;
            Record::refused(&session, &host, refusal.word()).log();
            return;
        }
    };
    match action {
        Action::Tunnel { host, .. } => {
            if establish(&mut stream).await.is_err() {
                Record::refused(&session, &host, "unanswered").log();
                return;
            }
            let (up, down) = tunnel::pump_both(stream, upstream).await;
            Record {
                session,
                host,
                status: "allowed",
                up,
                down,
            }
            .log();
        }
        Action::Forward { host, target, .. } => {
            let Some(head) = relay::parse(&head_text) else {
                let _ = respond(&mut stream, 400, "the request head is not HTTP/1.1").await;
                return;
            };
            let body = match relay::read_body(&mut stream, &head, leftover).await {
                Ok(body) => body,
                Err(sentence) => {
                    let _ = respond(&mut stream, 400, &sentence).await;
                    Record::refused(&session, &host, "malformed").log();
                    return;
                }
            };
            let request_bytes = upstream_request(&head, &host, &target, &body);
            let mut upstream = upstream;
            if let Err(error) = upstream.write_all(&request_bytes).await {
                let refusal = Refusal::Unreachable {
                    host: host.clone(),
                    detail: error.to_string(),
                };
                let _ = respond(&mut stream, refusal.status(), &refusal.sentence()).await;
                Record::refused(&session, &host, refusal.word()).log();
                return;
            }
            let down = AtomicU64::new(0);
            if let Err(error) = tunnel::pump(&mut upstream, &mut stream, &down).await {
                tracing::debug!(
                    target: "holosmith::pinned",
                    host = %host,
                    %error,
                    "the pinned proxy's response stream ended"
                );
            }
            let _ = stream.shutdown().await;
            Record {
                session,
                host,
                status: "allowed",
                up: request_bytes.len() as u64,
                down: down.load(Ordering::Relaxed),
            }
            .log();
        }
    }
}

fn port_of(action: &Action) -> u16 {
    match action {
        Action::Tunnel { port, .. } | Action::Forward { port, .. } => *port,
    }
}

/// Build the origin-form HTTP request sent to the allow-listed host.
fn upstream_request(head: &Head, host: &str, target: &str, body: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "{} {target} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n",
        head.method
    );
    for (name, value) in &head.headers {
        if not_forwarded(name) {
            continue;
        }
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    if head.content_length.is_some() || head.chunked || !body.is_empty() {
        out.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    out.push_str("\r\n");
    let mut bytes = out.into_bytes();
    bytes.extend_from_slice(body);
    bytes
}

/// Hop-by-hop and proxy-only headers a plain HTTP forward drops.
fn not_forwarded(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "host"
            | "connection"
            | "proxy-connection"
            | "keep-alive"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "content-length"
            | "expect"
            | "upgrade"
            | "proxy-authorization"
    )
}

async fn establish(stream: &mut TcpStream) -> std::io::Result<()> {
    stream
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .await?;
    stream.flush().await
}

async fn respond(stream: &mut TcpStream, status: u16, sentence: &str) -> std::io::Result<()> {
    let reason = match status {
        400 => "Bad Request",
        403 => "Forbidden",
        405 => "Method Not Allowed",
        502 => "Bad Gateway",
        _ => "Error",
    };
    let body = format!("{sentence}\n");
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body.as_bytes()).await?;
    stream.flush().await
}
