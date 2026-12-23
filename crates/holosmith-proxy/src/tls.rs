//! `holosmith proxy tls`: the TLS proxy that terminates HTTPS on the tailnet.
//!
//! The controller keeps its single loopback HTTP listener; this mode is the one non-loopback listener, and only on
//! the `tailscale0` IPv4 address on the port `control_origin` names. It derives the site host and port from
//! `control_origin` (which must be an `https://` origin on a valid non-zero port), forwards to the controller's
//! configured loopback `control_listen`, renders a Caddy internal-CA configuration under `<data_root>/tls`, and
//! `exec`s the pinned `caddy` binary so the Compose service is PID 1 and receives signals.
//!
//! It fails closed: no tailnet interface, no tailnet IPv4 address, a non-HTTPS origin or a port-0/invalid port, or
//! a non-loopback or port-0 `control_listen` refuses before anything is written or Caddy starts. There is no
//! fallback to `0.0.0.0`, loopback or another interface.

use std::fs;
use std::io::Write;
use std::net::{Ipv4Addr, SocketAddr};
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::os::unix::process::CommandExt as _;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

use crate::config::{Config, LoadError, Origin};

/// The tailnet interface whose IPv4 address the TLS proxy binds.
const TAILNET_INTERFACE: &str = "tailscale0";

/// The default HTTPS port: a site address on this port omits the explicit `:443`.
const HTTPS_DEFAULT_PORT: u16 = 443;

/// The Caddy binary the image installs with its file capability.
const CADDY_BINARY: &str = "caddy";

/// The `ip` binary the image installs through `iproute2`.
const IP_BINARY: &str = "ip";

/// The generated Caddyfile's name under `<data_root>/tls`.
const CADDYFILE_NAME: &str = "Caddyfile";

/// The exposed root certificate's name under `<data_root>/tls`.
const ROOT_CERT_NAME: &str = "root.crt";

/// Where Caddy's internal CA stores its root certificate under `XDG_DATA_HOME`.
const ROOT_CERT_TARGET: &str = "caddy/pki/authorities/local/root.crt";

/// Caddy's configuration home under `<data_root>/tls`, given as `XDG_CONFIG_HOME`.
const CONFIG_DIR: &str = "config";

/// The site host and port the TLS proxy serves, derived from `control_origin`.
#[derive(Debug)]
struct Site {
    host: String,
    port: u16,
}

/// Validate the origin and derive the served site: HTTPS only, a valid non-zero port and a Caddy-safe host.
fn site(origin: &Origin) -> Result<Site, String> {
    let value = origin.as_str();
    let advice = "set control_origin = \"https://<tailnet name>[:port]\" so the TLS proxy serves the host and port the browser opens";
    if !value.starts_with("https://") {
        return Err(format!(
            "control_origin {value:?} is not an https:// origin: {advice}"
        ));
    }
    let Some(host) = origin.host() else {
        return Err(format!("control_origin {value:?} names no host: {advice}"));
    };
    if !valid_site_host(host) {
        return Err(format!(
            "control_origin {value:?} names host {host:?}, which is not a DNS name, IPv4 address or bracketed IPv6 literal a Caddy site address can carry: {advice}"
        ));
    }
    let Some(port) = origin.port() else {
        return Err(format!(
            "control_origin {value:?} names no valid port (1-65535): {advice}"
        ));
    };
    if port == 0 {
        return Err(format!(
            "control_origin {value:?} names port 0, which the TLS proxy cannot serve: {advice}"
        ));
    }
    Ok(Site {
        host: host.to_string(),
        port,
    })
}

/// Whether `host` is safe to put in a Caddy site address: a DNS/IPv4-shaped name or a bracketed IPv6 literal.
fn valid_site_host(host: &str) -> bool {
    if let Some(inner) = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    {
        return !inner.is_empty() && inner.parse::<std::net::Ipv6Addr>().is_ok();
    }
    !host.is_empty()
        && host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_'))
}

/// The controller listener the TLS proxy forwards to: the configured `control_listen`, which must be a fixed
/// loopback port because the TLS proxy is the machine's only non-loopback listener.
fn upstream(config: &Config) -> Result<SocketAddr, String> {
    let listen = config.control_listen;
    if !listen.ip().is_loopback() {
        return Err(format!(
            "control_listen {listen} is not a loopback address: the TLS proxy forwards only to the controller's loopback listener, so set control_listen = \"127.0.0.1:8080\""
        ));
    }
    if listen.port() == 0 {
        return Err(format!(
            "control_listen {listen} names port 0 (the kernel's port), which the TLS proxy cannot forward to: set a fixed loopback port"
        ));
    }
    Ok(listen)
}

/// Parse the one IPv4 address out of `ip -4 -o addr show dev <interface>` output.
fn parse_tailnet_ipv4(interface: &str, output: &str) -> Result<Ipv4Addr, String> {
    let hint = format!(
        "is Tailscale or Headscale up on this machine? the TLS proxy binds {interface}'s one IPv4 address and falls back to no other address"
    );
    let mut found: Option<Ipv4Addr> = None;
    for line in output.lines() {
        let mut fields = line.split_whitespace();
        while let Some(token) = fields.next() {
            if token != "inet" {
                continue;
            }
            let Some(field) = fields.next() else {
                return Err(format!(
                    "{interface} reported `inet` without an address: {hint}"
                ));
            };
            let Some((address, prefix)) = field.split_once('/') else {
                return Err(format!(
                    "{interface} reported {field:?} without a prefix length: {hint}"
                ));
            };
            let Ok(prefix) = prefix.parse::<u8>() else {
                return Err(format!(
                    "{interface} reported {field:?} with a non-numeric prefix length: {hint}"
                ));
            };
            if prefix > 32 {
                return Err(format!(
                    "{interface} reported {field:?} with an IPv4 prefix longer than 32: {hint}"
                ));
            }
            let Ok(address) = address.parse::<Ipv4Addr>() else {
                return Err(format!(
                    "{interface} reported {field:?}, which is not an IPv4 address: {hint}"
                ));
            };
            if found.is_some() {
                return Err(format!(
                    "{interface} has more than one IPv4 address, and the TLS proxy can bind only its one tailnet address: {hint}"
                ));
            }
            found = Some(address);
        }
    }
    found.ok_or_else(|| format!("no IPv4 address on {interface}: {hint}"))
}

/// Discover the one IPv4 address of the tailnet interface by running `ip -4 -o addr show dev <interface>`.
fn discover_tailnet_ipv4(interface: &str) -> Result<Ipv4Addr, String> {
    let output = Command::new(IP_BINARY)
        .args(["-4", "-o", "addr", "show", "dev", interface])
        .output()
        .map_err(|error| {
            format!(
                "cannot run `{IP_BINARY} -4 -o addr show dev {interface}` (the image installs iproute2): {error}"
            )
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        let detail = if detail.is_empty() {
            String::new()
        } else {
            format!(": {detail}")
        };
        return Err(format!(
            "`{IP_BINARY} -4 -o addr show dev {interface}` failed ({}){detail}: is Tailscale or Headscale up on this machine?",
            output.status
        ));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    parse_tailnet_ipv4(interface, &text)
}

/// The Caddy site address for a host and port: the bare `https://host` on the default 443, else `https://host:port`.
fn site_address(host: &str, port: u16) -> String {
    if port == HTTPS_DEFAULT_PORT {
        format!("https://{host}")
    } else {
        format!("https://{host}:{port}")
    }
}

/// Render the measured internal-CA Caddyfile.
///
/// `admin off` keeps the local admin port 2019 closed; `auto_https disable_redirects` keeps port 80 closed;
/// `skip_install_trust` stops Caddy writing to a trust store this unprivileged process does not own (the operator
/// installs `root.crt`); `protocols h1 h2` keeps HTTP/3/UDP off; `tls internal` issues the browser certificate from
/// the state root's internal CA; and `flush_interval -1` streams SSE and leaves WebSocket upgrades unbuffered. The
/// site address carries the origin's host and port, the `bind` address is the tailnet IPv4 only, and `upstream` is
/// the controller's configured loopback listener.
fn render_caddyfile(host: &str, port: u16, bind: Ipv4Addr, upstream: SocketAddr) -> String {
    let mut text = String::from(
        "{
    admin off
    auto_https disable_redirects
    skip_install_trust
    servers {
        protocols h1 h2
    }
}

",
    );
    text.push_str(&format!(
        "{} {{
    bind {bind}
    tls internal
    reverse_proxy {upstream} {{
        flush_interval -1
    }}
}}
",
        site_address(host, port)
    ));
    text
}

/// Everything the TLS proxy writes before it execs Caddy.
struct TlsPlan {
    host: String,
    port: u16,
    bind: Ipv4Addr,
    upstream: SocketAddr,
    tls_dir: PathBuf,
}

impl TlsPlan {
    fn caddyfile(&self) -> PathBuf {
        self.tls_dir.join(CADDYFILE_NAME)
    }

    fn root_cert(&self) -> PathBuf {
        self.tls_dir.join(ROOT_CERT_NAME)
    }
}

/// Prepare `<data_root>/tls`: a 0700 directory, an atomic 0600 Caddyfile and a relative `root.crt` symlink into
/// Caddy's internal-CA state, so moving the data root keeps the exposed certificate valid.
fn prepare(plan: &TlsPlan) -> Result<(), String> {
    fs::create_dir_all(&plan.tls_dir)
        .map_err(|error| format!("cannot create {}: {error}", plan.tls_dir.display()))?;
    fs::set_permissions(&plan.tls_dir, fs::Permissions::from_mode(0o700))
        .map_err(|error| format!("cannot set {} to 0700: {error}", plan.tls_dir.display()))?;
    let config_dir = plan.tls_dir.join(CONFIG_DIR);
    fs::create_dir_all(&config_dir)
        .map_err(|error| format!("cannot create {}: {error}", config_dir.display()))?;
    fs::set_permissions(&config_dir, fs::Permissions::from_mode(0o700))
        .map_err(|error| format!("cannot set {} to 0700: {error}", config_dir.display()))?;
    write_caddyfile(
        &plan.caddyfile(),
        &render_caddyfile(&plan.host, plan.port, plan.bind, plan.upstream),
    )?;
    prepare_root_certificate(&plan.root_cert())?;
    Ok(())
}

/// Write the Caddyfile through a 0600 temporary in the same directory and one rename, removing the temporary on
/// failure so a half-written configuration never sits at the final path.
fn write_caddyfile(path: &PathBuf, text: &str) -> Result<(), String> {
    let temporary = path.with_file_name(format!(".{CADDYFILE_NAME}.tmp"));
    let written = (|| -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temporary)?;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        file.write_all(text.as_bytes())?;
        drop(file);
        fs::rename(&temporary, path)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        Ok(())
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&temporary);
        return Err(format!(
            "cannot write the Caddyfile at {}: {error}",
            path.display()
        ));
    }
    Ok(())
}

/// Expose the internal-CA root through a relative symlink at `root.crt`, replacing an existing file or symlink but
/// refusing a directory or other non-file.
fn prepare_root_certificate(path: &PathBuf) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            let kind = metadata.file_type();
            if kind.is_dir() {
                return Err(format!(
                    "cannot replace {} with the root certificate symlink: it is a directory",
                    path.display()
                ));
            }
            if !(kind.is_file() || kind.is_symlink()) {
                return Err(format!(
                    "cannot replace {} with the root certificate symlink: it is not a regular file or symlink",
                    path.display()
                ));
            }
            fs::remove_file(path)
                .map_err(|error| format!("cannot replace {}: {error}", path.display()))?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("cannot inspect {}: {error}", path.display())),
    }
    std::os::unix::fs::symlink(ROOT_CERT_TARGET, path).map_err(|error| {
        format!(
            "cannot create the root certificate symlink {} -> {ROOT_CERT_TARGET}: {error}",
            path.display()
        )
    })
}

/// `holosmith proxy tls`: validate the origin, control listener and tailnet address, write the TLS state, and hand
/// over to Caddy.
pub(crate) fn run(config_path: Option<PathBuf>) -> ExitCode {
    crate::logging::init();
    let config = match Config::load(config_path) {
        Ok(loaded) => loaded.config,
        Err(LoadError::Invalid(problems)) => {
            eprint!("{problems}");
            return ExitCode::FAILURE;
        }
        Err(error) => {
            eprintln!("holosmith: proxy tls: the config could not be read: {error}");
            return ExitCode::FAILURE;
        }
    };
    let site = match site(&config.control_origin) {
        Ok(site) => site,
        Err(problem) => {
            eprintln!("holosmith: proxy tls: {problem}");
            return ExitCode::FAILURE;
        }
    };
    let upstream = match upstream(&config) {
        Ok(upstream) => upstream,
        Err(problem) => {
            eprintln!("holosmith: proxy tls: {problem}");
            return ExitCode::FAILURE;
        }
    };
    let bind = match discover_tailnet_ipv4(TAILNET_INTERFACE) {
        Ok(bind) => bind,
        Err(problem) => {
            eprintln!("holosmith: proxy tls: {problem}");
            return ExitCode::FAILURE;
        }
    };
    let plan = TlsPlan {
        host: site.host,
        port: site.port,
        bind,
        upstream,
        tls_dir: config.data_root.join("tls"),
    };
    if let Err(problem) = prepare(&plan) {
        eprintln!("holosmith: proxy tls: {problem}");
        return ExitCode::FAILURE;
    }
    tracing::info!(
        target: "holosmith::tls",
        host = %plan.host,
        port = plan.port,
        bind = %plan.bind,
        tls = %plan.tls_dir.display(),
        "the TLS proxy is starting Caddy"
    );
    let error = Command::new(CADDY_BINARY)
        .args(["run", "--config"])
        .arg(plan.caddyfile())
        .args(["--adapter", "caddyfile"])
        .env("XDG_DATA_HOME", &plan.tls_dir)
        .env("XDG_CONFIG_HOME", plan.tls_dir.join(CONFIG_DIR))
        .exec();
    eprintln!("holosmith: proxy tls: cannot run {CADDY_BINARY}: {error}");
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Origin;
    use std::path::Path;

    const EXPECTED_CADDYFILE: &str = include_str!("../tests/fixtures/tls/Caddyfile.expected");
    const VALID_IP_OUTPUT: &str = include_str!("../tests/fixtures/tls/ip-output");

    /// A temporary directory that removes itself, so tests leave nothing behind.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(label: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("holosmith-tls-{label}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("the scratch directory is creatable");
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path)
            .expect("the path exists")
            .permissions()
            .mode()
            & 0o777
    }

    fn plan_for(config: &Config) -> TlsPlan {
        TlsPlan {
            host: "laptop.tailnet.ts.net".to_string(),
            port: 443,
            bind: "100.64.0.7".parse().expect("an IPv4 address"),
            upstream: upstream(config).expect("the config has a loopback upstream"),
            tls_dir: config.data_root.join("tls"),
        }
    }

    #[test]
    fn site_accepts_https_and_derives_the_host_and_port() {
        for (origin, host, port) in [
            (
                "https://laptop.tailnet.ts.net",
                "laptop.tailnet.ts.net",
                443,
            ),
            (
                "https://laptop.tailnet.ts.net:443",
                "laptop.tailnet.ts.net",
                443,
            ),
            (
                "https://laptop.tailnet.ts.net:8080",
                "laptop.tailnet.ts.net",
                8080,
            ),
            (
                "https://laptop.tailnet.ts.net:8443",
                "laptop.tailnet.ts.net",
                8443,
            ),
            ("https://[fd7a:115c:a1e0::1]", "[fd7a:115c:a1e0::1]", 443),
            (
                "https://[fd7a:115c:a1e0::1]:8080",
                "[fd7a:115c:a1e0::1]",
                8080,
            ),
        ] {
            let origin = Origin::parse(origin).expect("a valid origin");
            let site = site(&origin).expect("an HTTPS origin on a valid port is accepted");
            assert_eq!((site.host.as_str(), site.port), (host, port));
        }
    }

    #[test]
    fn site_refuses_http_invalid_ports_and_unsafe_hosts() {
        for (text, needle) in [
            ("http://laptop.tailnet.ts.net", "https://"),
            ("http://laptop.tailnet.ts.net:443", "https://"),
            ("https://laptop.tailnet.ts.net:0", "port 0"),
            ("https://laptop.tailnet.ts.net:abc", "port"),
            ("https://laptop.tailnet.ts.net:99999", "port"),
            ("https://laptop{evil}", "Caddy"),
            ("https://laptop.tailnet.ts.net:443:443", "Caddy"),
            ("https://:443", "host"),
        ] {
            let origin = Origin::parse(text).expect("the config parser allows this origin text");
            let problem = site(&origin).expect_err("an unsafe or invalid-port origin is refused");
            assert!(problem.contains("control_origin"), "{text}: {problem}");
            assert!(problem.contains(text), "{text}: {problem}");
            assert!(problem.contains(needle), "{text}: {problem}");
        }
    }

    #[test]
    fn site_address_omits_only_the_default_https_port() {
        assert_eq!(
            site_address("laptop.tailnet.ts.net", 443),
            "https://laptop.tailnet.ts.net"
        );
        assert_eq!(
            site_address("laptop.tailnet.ts.net", 8080),
            "https://laptop.tailnet.ts.net:8080"
        );
    }

    #[test]
    fn parse_tailnet_ipv4_reads_one_inet_address_and_refuses_others() {
        assert_eq!(
            parse_tailnet_ipv4("tailscale0", VALID_IP_OUTPUT)
                .expect("one IPv4 address is accepted"),
            "100.64.0.7".parse::<Ipv4Addr>().expect("an IPv4 address")
        );

        for output in [
            "",
            "7: tailscale0    inet 100.64.0.7 scope global tailscale0\n",
            "7: tailscale0    inet 100.64.0.7/33 scope global tailscale0\n",
            "7: tailscale0    inet 100.64.0.7/abc scope global tailscale0\n",
            "7: tailscale0    inet not-an-address/32 scope global tailscale0\n",
            "7: tailscale0    inet 100.64.0.7/32 scope global tailscale0\n7: tailscale0    inet 100.64.0.8/32 scope global tailscale0\n",
            "7: tailscale0    inet\n",
        ] {
            let problem = parse_tailnet_ipv4("tailscale0", output)
                .expect_err("no, malformed or multiple IPv4 addresses are refused");
            assert!(problem.contains("tailscale0"), "{output:?}: {problem}");
            assert!(problem.contains("Tailscale"), "{output:?}: {problem}");
            assert!(problem.contains("Headscale"), "{output:?}: {problem}");
        }
    }

    #[test]
    fn upstream_is_the_configured_loopback_fixed_port() {
        let mut config = Config::default();
        assert_eq!(
            upstream(&config).expect("the default control_listen is loopback"),
            "127.0.0.1:8080"
                .parse::<SocketAddr>()
                .expect("a socket address")
        );
        config.control_listen = "127.0.0.1:9443".parse().expect("a socket address");
        assert_eq!(
            upstream(&config).expect("a custom loopback port is accepted"),
            "127.0.0.1:9443"
                .parse::<SocketAddr>()
                .expect("a socket address")
        );
        config.control_listen = "[::1]:9443".parse().expect("a socket address");
        assert_eq!(
            upstream(&config).expect("IPv6 loopback is accepted"),
            "[::1]:9443"
                .parse::<SocketAddr>()
                .expect("a socket address")
        );
        for (listen, needle) in [
            ("0.0.0.0:8080", "loopback"),
            ("192.168.1.5:8080", "loopback"),
            ("127.0.0.1:0", "port 0"),
        ] {
            config.control_listen = listen.parse().expect("a socket address");
            let problem =
                upstream(&config).expect_err("a non-loopback or port-0 listen is refused");
            assert!(problem.contains("control_listen"), "{listen}: {problem}");
            assert!(problem.contains(listen), "{listen}: {problem}");
            assert!(problem.contains(needle), "{listen}: {problem}");
        }
    }

    #[test]
    fn render_caddyfile_is_the_measured_internal_ca_configuration() {
        let bind = "100.64.0.7".parse::<Ipv4Addr>().expect("an IPv4 address");
        let upstream: SocketAddr = "127.0.0.1:8080".parse().expect("a socket address");
        let text = render_caddyfile("laptop.tailnet.ts.net", 443, bind, upstream);
        assert_eq!(text, EXPECTED_CADDYFILE);
        for needle in [
            "admin off",
            "auto_https disable_redirects",
            "skip_install_trust",
            "protocols h1 h2",
            "https://laptop.tailnet.ts.net",
            "bind 100.64.0.7",
            "tls internal",
            "reverse_proxy 127.0.0.1:8080",
            "flush_interval -1",
        ] {
            assert!(
                text.contains(needle),
                "the Caddyfile lacks {needle}: {text}"
            );
        }
        for forbidden in ["0.0.0.0", "header_up Host", "h3", "http://"] {
            assert!(
                !text.contains(forbidden),
                "the Caddyfile carries {forbidden}: {text}"
            );
        }
        assert!(text.ends_with('\n'));
    }

    #[test]
    fn render_caddyfile_carries_a_non_default_origin_port() {
        let bind = "100.64.0.7".parse::<Ipv4Addr>().expect("an IPv4 address");
        let upstream: SocketAddr = "127.0.0.1:8080".parse().expect("a socket address");
        let text = render_caddyfile("laptop.tailnet.ts.net", 8080, bind, upstream);
        assert!(
            text.contains("https://laptop.tailnet.ts.net:8080 {"),
            "{text}"
        );
        assert!(text.contains("bind 100.64.0.7"), "{text}");
        assert!(text.contains("reverse_proxy 127.0.0.1:8080"), "{text}");
    }

    #[test]
    fn prepare_writes_a_0700_state_directory_a_0600_caddyfile_and_a_relative_root_symlink() {
        let scratch = Scratch::new("prepare");
        let config = Config {
            data_root: scratch.0.join("data"),
            ..Config::default()
        };
        let bind = "100.64.0.7".parse::<Ipv4Addr>().expect("an IPv4 address");
        let plan = plan_for(&config);
        let caddyfile = plan.caddyfile();
        let root_cert = plan.root_cert();

        prepare(&plan).expect("the TLS plan prepares");
        prepare(&plan).expect("preparing again is idempotent");

        assert_eq!(mode(&plan.tls_dir), 0o700, "tls directory mode");
        assert_eq!(
            mode(&plan.tls_dir.join(CONFIG_DIR)),
            0o700,
            "Caddy config home mode"
        );
        assert_eq!(mode(&caddyfile), 0o600, "Caddyfile mode");
        assert_eq!(
            fs::read_to_string(&caddyfile).expect("the Caddyfile is readable"),
            render_caddyfile(&plan.host, plan.port, bind, plan.upstream)
        );
        let metadata = fs::symlink_metadata(&root_cert).expect("root.crt exists");
        assert!(metadata.file_type().is_symlink(), "root.crt is a symlink");
        assert_eq!(
            fs::read_link(&root_cert).expect("the symlink target is readable"),
            PathBuf::from(ROOT_CERT_TARGET)
        );

        let target = plan.tls_dir.join(ROOT_CERT_TARGET);
        fs::create_dir_all(target.parent().expect("the path has a parent"))
            .expect("target directory");
        fs::write(&target, b"the internal CA root").expect("the fake CA root");
        assert_eq!(
            fs::read(&root_cert).expect("the symlink resolves to the root certificate"),
            b"the internal CA root"
        );

        let moved = scratch.0.join("moved-data");
        fs::rename(plan.tls_dir.parent().expect("data root"), &moved).expect("the data root moves");
        assert_eq!(
            fs::read(moved.join("tls").join(ROOT_CERT_NAME)).expect("the moved symlink resolves"),
            b"the internal CA root"
        );
    }

    #[test]
    fn prepare_replaces_a_stale_root_certificate_file_and_refuses_a_directory() {
        let scratch = Scratch::new("root-cert");
        let config = Config {
            data_root: scratch.0.join("data"),
            ..Config::default()
        };
        let plan = plan_for(&config);
        let root_cert = plan.root_cert();
        fs::create_dir_all(&plan.tls_dir).expect("the TLS directory is creatable");
        fs::write(&root_cert, b"stale").expect("a stale file at root.crt");
        prepare(&plan).expect("a regular file at root.crt is replaced");
        assert!(
            fs::symlink_metadata(&root_cert)
                .expect("root.crt exists")
                .file_type()
                .is_symlink()
        );

        fs::remove_file(&root_cert).expect("remove the symlink");
        fs::create_dir(&root_cert).expect("a directory at root.crt");
        let problem = prepare(&plan).expect_err("a directory at root.crt is refused");
        assert!(
            problem.contains(&root_cert.display().to_string()),
            "{problem}"
        );
        assert!(problem.contains("directory"), "{problem}");
    }
}
