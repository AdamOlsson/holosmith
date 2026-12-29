//! The one place the pinned values live in the binary: compose.yaml's `x-build-args`, emitted as compile-time
//! environment by this crate's build script. `pins/pinned-hosts.txt` remains the runtime allow-list.

/// `pins/pinned-hosts.txt` exactly as stored: the fixed hosts the inner daemon's pinned-source proxy may reach.
const PINNED_HOSTS_FILE: &str = include_str!("../../../pins/pinned-hosts.txt");

/// The argument pi answers with its version, as the launch check and the fake pi ask it.
pub const VERSION_ARGUMENT: &str = "--version";

/// The pinned pi version, as `version` and later `doctor` report it.
pub fn pi_version() -> &'static str {
    env!("HOLOSMITH_PI_VERSION")
}

/// The pinned rust base's **whole reference** — tag and digest in one value — which every recipe with a rust stage
/// takes as `HOLOSMITH_RUST_IMAGE` (ADR-0118). One value from compose.yaml's x-build-args, so a bump is one edit.
pub fn rust_image() -> &'static str {
    env!("HOLOSMITH_RUST_IMAGE")
}

/// The pinned node base's whole reference, used by the session base recipe and the root Dockerfile's node stages.
pub fn node_image() -> &'static str {
    env!("HOLOSMITH_NODE_IMAGE")
}

/// The pinned `pi-subagents` version: the delegation extension the base image installs.
pub fn subagents_version() -> &'static str {
    env!("HOLOSMITH_SUBAGENTS_VERSION")
}

/// The pinned Debian `fd-find` package version: the `fd` search program the base image installs.
pub fn fd_find_version() -> &'static str {
    env!("HOLOSMITH_FD_FIND_VERSION")
}

/// The pinned Debian `ripgrep` package version: the `rg` search program the base image installs.
pub fn ripgrep_version() -> &'static str {
    env!("HOLOSMITH_RIPGREP_VERSION")
}

/// The Docker Engine package version pinned for the session recipe.
pub fn docker_ce_version() -> &'static str {
    env!("HOLOSMITH_DOCKER_CE_VERSION")
}

/// The Docker CLI package version pinned for the broker, cli and workspace images and the session recipe.
pub fn docker_cli_version() -> &'static str {
    env!("HOLOSMITH_DOCKER_CLI_VERSION")
}

/// The containerd package version pinned for the session recipe.
pub fn containerd_version() -> &'static str {
    env!("HOLOSMITH_CONTAINERD_VERSION")
}

/// The Docker buildx plugin version pinned for the session recipe.
pub fn docker_buildx_version() -> &'static str {
    env!("HOLOSMITH_DOCKER_BUILDX_VERSION")
}

/// The Docker Compose plugin version pinned for the cli/workspace images and the session recipe.
pub fn docker_compose_version() -> &'static str {
    env!("HOLOSMITH_DOCKER_COMPOSE_VERSION")
}

/// The pinned musl cross-toolchain tarball URL.
pub fn musl_toolchain_url() -> &'static str {
    env!("HOLOSMITH_MUSL_TOOLCHAIN_URL")
}

/// The pinned musl cross-toolchain tarball's SHA-256.
pub fn musl_toolchain_sha256() -> &'static str {
    env!("HOLOSMITH_MUSL_TOOLCHAIN_SHA256")
}

/// The fixed hosts `holosmith proxy pinned` allows when no `--allow-host` narrows it: the pinned source families
/// (Debian/Docker/Alpine mirrors, npm, crates.io, musl.cc, rust and the digest-pinned OCI registries).
///
/// One file parsed once, so the broker's container arguments and the proxy's own default cannot disagree, and a
/// project file has no key that can add one.
pub fn pinned_hosts() -> &'static [&'static str] {
    static HOSTS: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    HOSTS.get_or_init(|| {
        PINNED_HOSTS_FILE
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .collect()
    })
}

/// Why `host` is not a bare lowercase pinned host, or `None` when it is.
///
/// A pinned host is a bare lowercase DNS name of letters, digits, `-` and `.`, with at least one letter, no bracketed
/// IPv6 literal, wildcard, scheme, port, path or trailing root dot. The strictness is what makes one name one
/// allow-list entry and a typo a visible refusal.
pub fn pinned_host_problem(host: &str) -> Option<String> {
    if host.is_empty() {
        return Some("a pinned host must not be empty".to_string());
    }
    if host.len() > 253 {
        return Some(format!(
            "the pinned host {host:?} is longer than 253 characters"
        ));
    }
    if host.ends_with('.') {
        return Some(format!(
            "the pinned host {host:?} must not end with a root dot"
        ));
    }
    if host.split('.').any(|label| {
        label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    }) {
        return Some(format!(
            "{host:?} is not a bare lowercase hostname (DNS labels of lowercase letters, digits and `-`, no scheme, port or wildcard)"
        ));
    }
    if !host.bytes().any(|byte| byte.is_ascii_lowercase()) {
        return Some(format!("{host:?} is not a host name"));
    }
    None
}
