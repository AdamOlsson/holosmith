//! The fixed pinned-source allow-list: one pin file, one reader, and no project input.

use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the repository root above the crate directory exists")
}

#[test]
fn pinned_hosts_are_the_pin_file_content() {
    let contents = std::fs::read_to_string(repo_root().join("pins/pinned-hosts.txt"))
        .expect("pins/pinned-hosts.txt is readable");
    let expected: Vec<&str> = contents
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    assert!(!expected.is_empty(), "pins/pinned-hosts.txt is empty");
    assert_eq!(holosmith_core::pins::pinned_hosts(), expected.as_slice());
}

#[test]
fn the_pin_covers_the_four_pinned_source_families_and_nothing_wildcarded() {
    let hosts = holosmith_core::pins::pinned_hosts();
    for host in [
        "deb.debian.org",
        "security.debian.org",
        "registry.npmjs.org",
        "musl.cc",
        "registry-1.docker.io",
    ] {
        assert!(hosts.contains(&host), "the pin lacks {host}: {hosts:?}");
    }
    let mut sorted = hosts.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(
        sorted.len(),
        hosts.len(),
        "the pin repeats a host: {hosts:?}"
    );
    for host in hosts {
        assert_eq!(
            holosmith_core::pins::pinned_host_problem(host),
            None,
            "{host} is not a bare lowercase host"
        );
        assert!(
            !host.contains('*'),
            "a wildcard is not a fixed host: {host}"
        );
    }
    for bad in [
        "",
        "Example.com",
        "https://deb.debian.org",
        "deb.debian.org:80",
        "*.debian.org",
        "deb.debian.org.",
        "deb debian",
    ] {
        assert!(
            holosmith_core::pins::pinned_host_problem(bad).is_some(),
            "{bad:?} should not be a pinned host"
        );
    }
}

#[test]
fn the_shared_pinned_proxy_values_are_one_set() {
    use holosmith_core::container;
    assert_eq!(container::PINNED_PROXY_NAME, "pinned-proxy");
    assert_eq!(container::PINNED_PROXY_ALIAS, container::PINNED_PROXY_NAME);
    assert_eq!(
        container::pinned_proxy_url(),
        format!("http://pinned-proxy:{}", container::PINNED_PROXY_PORT)
    );
    let config = container::docker_proxy_config();
    let parsed: serde_json::Value = serde_json::from_str(&config).expect("JSON");
    assert_eq!(
        parsed["proxies"]["default"]["httpProxy"],
        container::pinned_proxy_url()
    );
    assert_eq!(
        parsed["proxies"]["default"]["httpsProxy"],
        container::pinned_proxy_url()
    );
    assert!(
        parsed["proxies"]["default"]["noProxy"]
            .as_str()
            .is_some_and(|value| value.contains("localhost")),
        "{config}"
    );
    let env = container::dockerd_proxy_environment();
    for key in ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"] {
        assert_eq!(
            env.iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| value.as_str()),
            Some(container::pinned_proxy_url().as_str()),
            "{key} in {env:?}"
        );
    }
    for key in ["NO_PROXY", "no_proxy"] {
        assert_eq!(
            env.iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| value.as_str()),
            Some(container::PINNED_NO_PROXY),
            "{key} in {env:?}"
        );
    }
    let apt = container::apt_proxy_config_for("http://pinned-proxy:3129");
    assert!(
        apt.contains("Acquire::http::Proxy \"http://pinned-proxy:3129\";"),
        "{apt}"
    );
    assert!(
        apt.contains("Acquire::https::Proxy \"http://pinned-proxy:3129\";"),
        "{apt}"
    );
    let npm = container::npm_config_for("http://pinned-proxy:3129");
    assert!(npm.contains("proxy=http://pinned-proxy:3129"), "{npm}");
    assert!(
        npm.contains("https-proxy=http://pinned-proxy:3129"),
        "{npm}"
    );
    assert!(
        npm.contains("registry=https://registry.npmjs.org/"),
        "{npm}"
    );
}
