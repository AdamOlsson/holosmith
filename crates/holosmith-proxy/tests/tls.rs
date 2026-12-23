//! `holosmith-proxy tls`: the executable's refusal order, rendered Caddyfile, state modes and Caddy hand-over,
//! driven with stand-in `ip` and `caddy` scripts on `PATH` and no network or tailnet.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A temporary directory that removes itself.
struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("holosmith-tls-it-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("the scratch directory is creatable");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/tls")
        .join(name)
}

fn fixture_text(name: &str) -> String {
    fs::read_to_string(fixture_path(name)).expect("the TLS fixture is readable")
}

fn write_executable(path: &Path, text: &str) {
    fs::write(path, text).expect("the stand-in script is writable");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .expect("the stand-in script is executable");
}

fn fake_bin(scratch: &Scratch, label: &str) -> PathBuf {
    let bin = scratch.path().join(format!("bin-{label}"));
    fs::create_dir_all(&bin).expect("the stand-in bin directory is creatable");
    write_executable(&bin.join("ip"), &fixture_text("ip"));
    write_executable(&bin.join("caddy"), &fixture_text("caddy"));
    bin
}

fn path_with(bin: &Path) -> String {
    match std::env::var("PATH") {
        Ok(existing) if !existing.is_empty() => format!("{}:{existing}", bin.display()),
        _ => bin.display().to_string(),
    }
}

fn write_config(scratch: &Scratch, data_root: &Path, origin: &str) -> PathBuf {
    write_config_with_listen(scratch, data_root, origin, "127.0.0.1:8080")
}

fn write_config_with_listen(
    scratch: &Scratch,
    data_root: &Path,
    origin: &str,
    control_listen: &str,
) -> PathBuf {
    let projects = scratch.path().join("projects");
    let path = scratch.path().join("config.toml");
    let text = format!(
        "control_listen = {control_listen:?}\ncontrol_origin = {origin:?}\ndata_root = {:?}\nprojects_root = {:?}\n",
        data_root.to_path_buf(),
        projects
    );
    fs::write(&path, text).expect("the config file is writable");
    path
}

fn run_tls(config: &Path, path_value: &str, env: &[(&str, &str)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_holosmith-proxy"));
    command
        .arg("--config")
        .arg(config)
        .arg("tls")
        .env("PATH", path_value);
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().expect("holosmith-proxy runs")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn a_non_https_or_invalid_port_origin_is_refused_before_tailnet_or_state() {
    for (index, (origin, needle)) in [
        ("http://laptop.tailnet.ts.net", "https://"),
        ("https://laptop.tailnet.ts.net:0", "port 0"),
        ("https://laptop.tailnet.ts.net:abc", "port"),
        ("https://laptop{evil}", "Caddy"),
    ]
    .into_iter()
    .enumerate()
    {
        let scratch = Scratch::new(&format!("origin-{index}"));
        let bin = fake_bin(&scratch, "origin");
        let data_root = scratch.path().join("data");
        let config = write_config(&scratch, &data_root, origin);
        let ip_file = fixture_path("ip-output");
        let ip_capture = scratch.path().join("ip.calls");
        let caddy_capture = scratch.path().join("caddy.calls");
        let path_value = path_with(&bin);
        let output = run_tls(
            &config,
            &path_value,
            &[
                ("TLS_IP_CAPTURE", &ip_capture.display().to_string()),
                ("TLS_IP_FILE", &ip_file.display().to_string()),
                ("TLS_CAPTURE", &caddy_capture.display().to_string()),
                ("TLS_CREATE_ROOT", "1"),
            ],
        );
        assert!(!output.status.success(), "{origin}: expected failure");
        let error = stderr(&output);
        assert!(error.contains("control_origin"), "{origin}: {error}");
        assert!(error.contains(origin), "{origin}: {error}");
        assert!(error.contains(needle), "{origin}: {error}");
        assert!(
            !ip_capture.exists(),
            "{origin}: ip was invoked before the origin check"
        );
        assert!(!caddy_capture.exists(), "{origin}: caddy was invoked");
        assert!(
            !data_root.join("tls").exists(),
            "{origin}: tls state was written"
        );
    }
}

#[test]
fn a_missing_failing_malformed_or_multiple_tailnet_address_fails_closed() {
    for (label, ip_exit, ip_stderr, ip_output, path_has_ip) in [
        ("absent-ip", None, None, None, false),
        (
            "failing-device",
            Some("1"),
            Some("Device \"tailscale0\" does not exist."),
            None,
            true,
        ),
        ("empty-output", None, None, Some(""), true),
        (
            "malformed-output",
            None,
            None,
            Some("7: tailscale0    inet 100.64.0.7/33 scope global tailscale0\n"),
            true,
        ),
        (
            "multiple-addresses",
            None,
            None,
            Some(
                "7: tailscale0    inet 100.64.0.7/32 scope global tailscale0\n\
                 7: tailscale0    inet 100.64.0.8/32 scope global tailscale0\n",
            ),
            true,
        ),
    ] {
        let scratch = Scratch::new(label);
        let bin = fake_bin(&scratch, label);
        let empty_bin = scratch.path().join("empty-bin");
        fs::create_dir_all(&empty_bin).expect("the empty bin directory is creatable");
        let data_root = scratch.path().join("data");
        let config = write_config(&scratch, &data_root, "https://laptop.tailnet.ts.net");
        let ip_file = scratch.path().join("ip.txt");
        if let Some(text) = ip_output {
            fs::write(&ip_file, text).expect("the stand-in ip output is writable");
        }
        let ip_capture = scratch.path().join("ip.calls");
        let caddy_capture = scratch.path().join("caddy.calls");
        let mut env: Vec<(&str, String)> = vec![
            ("TLS_IP_CAPTURE", ip_capture.display().to_string()),
            ("TLS_IP_FILE", ip_file.display().to_string()),
            ("TLS_CAPTURE", caddy_capture.display().to_string()),
            ("TLS_CREATE_ROOT", "1".to_string()),
        ];
        if let Some(exit) = ip_exit {
            env.push(("TLS_IP_STATUS", exit.to_string()));
        }
        if let Some(text) = ip_stderr {
            env.push(("TLS_IP_STDERR", text.to_string()));
        }
        let env: Vec<(&str, &str)> = env
            .iter()
            .map(|(key, value)| (*key, value.as_str()))
            .collect();
        let path_value = if path_has_ip {
            path_with(&bin)
        } else {
            empty_bin.display().to_string()
        };
        let output = run_tls(&config, &path_value, &env);
        assert!(!output.status.success(), "{label}: expected failure");
        let error = stderr(&output);
        assert!(error.contains("tailscale0"), "{label}: {error}");
        if path_has_ip {
            assert!(
                error.contains("Tailscale") && error.contains("Headscale"),
                "{label}: {error}"
            );
            assert!(ip_capture.exists(), "{label}: ip was not invoked");
        } else {
            assert!(
                error.contains("iproute2") || error.contains("ip"),
                "{label}: {error}"
            );
        }
        assert!(!caddy_capture.exists(), "{label}: caddy was invoked");
        assert!(
            !data_root.join("tls").exists(),
            "{label}: tls state was written"
        );
    }
}

#[test]
fn a_valid_origin_and_tailnet_address_prepare_state_and_exec_caddy() {
    let scratch = Scratch::new("valid");
    let bin = fake_bin(&scratch, "valid");
    let data_root = scratch.path().join("custom-data");
    let config = write_config(&scratch, &data_root, "https://laptop.tailnet.ts.net");
    let ip_file = fixture_path("ip-output");
    let ip_capture = scratch.path().join("ip.calls");
    let caddy_capture = scratch.path().join("caddy.calls");
    let path_value = path_with(&bin);
    let output = run_tls(
        &config,
        &path_value,
        &[
            ("TLS_IP_CAPTURE", &ip_capture.display().to_string()),
            ("TLS_IP_FILE", &ip_file.display().to_string()),
            ("TLS_CAPTURE", &caddy_capture.display().to_string()),
            ("TLS_CREATE_ROOT", "1"),
            ("TLS_ROOT_BYTES", "ca-root-from-caddy"),
        ],
    );
    let error = stderr(&output);
    assert!(output.status.success(), "expected success, stderr: {error}");
    assert_eq!(
        fs::read_to_string(&ip_capture).expect("ip was invoked"),
        "-4 -o addr show dev tailscale0\n"
    );
    let tls_dir = data_root.join("tls");
    let caddyfile = tls_dir.join("Caddyfile");
    let root_cert = tls_dir.join("root.crt");
    assert_eq!(
        fs::read_to_string(&caddy_capture).expect("caddy was invoked"),
        format!(
            "arg1=run\narg2=--config\narg3={}\narg4=--adapter\narg5=caddyfile\n\
             XDG_DATA_HOME={}\nXDG_CONFIG_HOME={}\n",
            caddyfile.display(),
            tls_dir.display(),
            tls_dir.join("config").display()
        )
    );
    let expected_caddyfile = fixture_text("Caddyfile.expected");
    assert_eq!(
        fs::read_to_string(&caddyfile).expect("the Caddyfile exists"),
        expected_caddyfile
    );
    for (path, expected_mode) in [
        (tls_dir.clone(), 0o700),
        (tls_dir.join("config"), 0o700),
        (caddyfile, 0o600),
    ] {
        let mode = fs::metadata(&path)
            .expect("the state path exists")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, expected_mode, "{} mode", path.display());
    }
    assert_eq!(
        fs::read_link(&root_cert).expect("root.crt is a symlink"),
        PathBuf::from("caddy/pki/authorities/local/root.crt")
    );
    assert_eq!(
        fs::read(&root_cert).expect("the exposed root certificate resolves"),
        b"ca-root-from-caddy"
    );
    assert_eq!(
        fs::metadata(tls_dir.join("caddy/pki/authorities/local/root.crt"))
            .expect("Caddy created its internal root")
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert!(error.contains("host=laptop.tailnet.ts.net"), "{error}");
    assert!(error.contains("bind=100.64.0.7"), "{error}");
    assert!(error.contains(&tls_dir.display().to_string()), "{error}");
}

#[test]
fn a_non_default_origin_port_is_the_served_port_and_rendered_site_address() {
    let scratch = Scratch::new("port");
    let bin = fake_bin(&scratch, "port");
    let data_root = scratch.path().join("data");
    let config = write_config(&scratch, &data_root, "https://laptop.tailnet.ts.net:8080");
    let ip_file = fixture_path("ip-output");
    let caddy_capture = scratch.path().join("caddy.calls");
    let output = run_tls(
        &config,
        &path_with(&bin),
        &[
            ("TLS_IP_FILE", &ip_file.display().to_string()),
            ("TLS_CAPTURE", &caddy_capture.display().to_string()),
            ("TLS_CREATE_ROOT", "1"),
            ("TLS_ROOT_BYTES", "ca-root-port"),
        ],
    );
    let error = stderr(&output);
    assert!(output.status.success(), "expected success, stderr: {error}");
    assert!(error.contains("port=8080"), "{error}");
    let expected = fixture_text("Caddyfile.expected").replace(
        "https://laptop.tailnet.ts.net {",
        "https://laptop.tailnet.ts.net:8080 {",
    );
    assert_eq!(
        fs::read_to_string(data_root.join("tls/Caddyfile")).expect("the Caddyfile exists"),
        expected
    );
}

#[test]
fn moving_the_data_root_keeps_the_exposed_root_certificate_valid() {
    let scratch = Scratch::new("move");
    let bin = fake_bin(&scratch, "move");
    let original = scratch.path().join("data-a");
    let config = write_config(&scratch, &original, "https://laptop.tailnet.ts.net");
    let ip_file = fixture_path("ip-output");
    let caddy_capture = scratch.path().join("caddy-first.calls");
    let path_value = path_with(&bin);
    let first = run_tls(
        &config,
        &path_value,
        &[
            ("TLS_IP_FILE", &ip_file.display().to_string()),
            ("TLS_CAPTURE", &caddy_capture.display().to_string()),
            ("TLS_CREATE_ROOT", "1"),
            ("TLS_ROOT_BYTES", "ca-root-persistent"),
        ],
    );
    assert!(
        first.status.success(),
        "first run failed: {}",
        stderr(&first)
    );
    let moved = scratch.path().join("data-b");
    fs::rename(&original, &moved).expect("the data root moves");
    let config = write_config(&scratch, &moved, "https://laptop.tailnet.ts.net");
    let second_capture = scratch.path().join("caddy-second.calls");
    let second = run_tls(
        &config,
        &path_value,
        &[
            ("TLS_IP_FILE", &ip_file.display().to_string()),
            ("TLS_CAPTURE", &second_capture.display().to_string()),
        ],
    );
    assert!(
        second.status.success(),
        "second run failed: {}",
        stderr(&second)
    );
    let root_cert = moved.join("tls/root.crt");
    assert_eq!(
        fs::read_link(&root_cert).expect("the moved symlink is readable"),
        PathBuf::from("caddy/pki/authorities/local/root.crt")
    );
    assert_eq!(
        fs::read(&root_cert).expect("the moved symlink still resolves"),
        b"ca-root-persistent"
    );
    let capture = fs::read_to_string(&second_capture).expect("second caddy capture");
    assert!(
        capture.contains(&moved.join("tls/Caddyfile").display().to_string()),
        "{capture}"
    );
    assert!(
        capture.contains(&format!("XDG_DATA_HOME={}", moved.join("tls").display())),
        "{capture}"
    );
}

#[test]
fn a_custom_loopback_control_listen_is_the_reverse_proxy_upstream() {
    let scratch = Scratch::new("custom-listen");
    let bin = fake_bin(&scratch, "custom-listen");
    let data_root = scratch.path().join("data");
    let config = write_config_with_listen(
        &scratch,
        &data_root,
        "https://laptop.tailnet.ts.net",
        "127.0.0.1:9443",
    );
    let ip_file = fixture_path("ip-output");
    let caddy_capture = scratch.path().join("caddy.calls");
    let output = run_tls(
        &config,
        &path_with(&bin),
        &[
            ("TLS_IP_FILE", &ip_file.display().to_string()),
            ("TLS_CAPTURE", &caddy_capture.display().to_string()),
            ("TLS_CREATE_ROOT", "1"),
            ("TLS_ROOT_BYTES", "ca-root-custom"),
        ],
    );
    let error = stderr(&output);
    assert!(output.status.success(), "expected success, stderr: {error}");
    let expected = fixture_text("Caddyfile.expected").replace(
        "reverse_proxy 127.0.0.1:8080",
        "reverse_proxy 127.0.0.1:9443",
    );
    assert_eq!(
        fs::read_to_string(data_root.join("tls/Caddyfile")).expect("the Caddyfile exists"),
        expected
    );
}

#[test]
fn a_non_loopback_or_port_zero_control_listen_is_refused_before_tailnet_or_state() {
    for (index, (listen, needle)) in [
        ("0.0.0.0:8080", "loopback"),
        ("192.168.1.5:8080", "loopback"),
        ("127.0.0.1:0", "port 0"),
    ]
    .into_iter()
    .enumerate()
    {
        let scratch = Scratch::new(&format!("listen-{index}"));
        let bin = fake_bin(&scratch, "listen");
        let data_root = scratch.path().join("data");
        let config = write_config_with_listen(
            &scratch,
            &data_root,
            "https://laptop.tailnet.ts.net",
            listen,
        );
        let ip_file = fixture_path("ip-output");
        let ip_capture = scratch.path().join("ip.calls");
        let caddy_capture = scratch.path().join("caddy.calls");
        let output = run_tls(
            &config,
            &path_with(&bin),
            &[
                ("TLS_IP_CAPTURE", &ip_capture.display().to_string()),
                ("TLS_IP_FILE", &ip_file.display().to_string()),
                ("TLS_CAPTURE", &caddy_capture.display().to_string()),
                ("TLS_CREATE_ROOT", "1"),
            ],
        );
        assert!(!output.status.success(), "{listen}: expected failure");
        let error = stderr(&output);
        assert!(error.contains("control_listen"), "{listen}: {error}");
        assert!(error.contains(listen), "{listen}: {error}");
        assert!(error.contains(needle), "{listen}: {error}");
        assert!(
            !ip_capture.exists(),
            "{listen}: ip was invoked before the control_listen check"
        );
        assert!(!caddy_capture.exists(), "{listen}: caddy was invoked");
        assert!(
            !data_root.join("tls").exists(),
            "{listen}: tls state was written"
        );
    }
}
