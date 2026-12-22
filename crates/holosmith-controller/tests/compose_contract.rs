//! The compose stack, root Dockerfile targets, recipes' ARG declarations and operator files as tracked text.
//!
//! These contracts need no daemon: `docker compose config` and the image builds measure the same files in the
//! gate and by hand, while this test catches a drift in names, targets, mounts, profiles or pinned literals early.

use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the repo root above the crate directory exists")
}

fn read(relative: &str) -> String {
    let path = repo_root().join(relative);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{} is readable: {error}", path.display()))
}

fn compose_arg(compose: &str, name: &str) -> String {
    let mut inside = false;
    for line in compose.lines() {
        if line.starts_with("x-build-args:") {
            inside = true;
            continue;
        }
        if !inside {
            continue;
        }
        if !line.is_empty() && !line.starts_with(' ') && !line.starts_with('#') {
            break;
        }
        let trimmed = line.trim();
        if let Some((key, value)) = trimmed.split_once(':')
            && key.trim() == name
        {
            return value
                .split('#')
                .next()
                .unwrap_or_default()
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .to_string();
        }
    }
    panic!("compose.yaml x-build-args names no {name}");
}

/// One compose service's block, from its two-space header up to the next service header or a top-level key.
fn service(compose: &str, name: &str) -> String {
    let header = format!("  {name}:\n");
    let start = compose
        .find(&header)
        .unwrap_or_else(|| panic!("compose.yaml has no service {name}"));
    let rest = &compose[start + header.len()..];
    let end = rest
        .lines()
        .scan(0usize, |offset, line| {
            let at = *offset;
            *offset += line.len() + 1;
            Some((at, line))
        })
        .find(|(_, line)| {
            (!line.is_empty() && !line.starts_with(' '))
                || line.starts_with("  ")
                    && !line.starts_with("   ")
                    && line.trim_end().ends_with(':')
                    && line != &format!("  {name}:")
        })
        .map(|(at, _)| at)
        .unwrap_or(rest.len());
    rest[..end].to_string()
}

/// Whether `block` has a long-syntax, read-only bind of `source` onto `target` that refuses to create a missing host
/// path.
fn has_strict_bind(block: &str, source: &str, target: &str) -> bool {
    let lines: Vec<&str> = block.lines().map(str::trim).collect();
    lines.iter().enumerate().any(|(index, line)| {
        if *line != "- type: bind" {
            return false;
        }
        let entry: Vec<&str> = lines[index + 1..]
            .iter()
            .copied()
            .take_while(|line| !line.starts_with("- "))
            .collect();
        let has = |expected: &str| entry.contains(&expected);
        has(&format!("source: {source}"))
            && has(&format!("target: {target}"))
            && has("read_only: true")
            && has("bind:")
            && has("create_host_path: false")
    })
}

#[test]
fn compose_has_the_fixed_single_machine_stack_and_pinned_build_args() {
    let compose = read("compose.yaml");
    assert!(compose.starts_with("name: holosmith\n"));
    assert!(compose.contains("x-build-args: &build-args\n"));

    // Every pinned value is a quoted string; image pins are tag@sha256:...
    for name in [
        "HOLOSMITH_RUST_IMAGE",
        "HOLOSMITH_NODE_IMAGE",
        "HOLOSMITH_ALPINE_IMAGE",
        "HOLOSMITH_DEBIAN_IMAGE",
        "HOLOSMITH_PI_VERSION",
        "HOLOSMITH_SUBAGENTS_VERSION",
        "HOLOSMITH_DOCKER_CE_VERSION",
        "HOLOSMITH_DOCKER_CLI_VERSION",
        "HOLOSMITH_CONTAINERD_VERSION",
        "HOLOSMITH_DOCKER_BUILDX_VERSION",
        "HOLOSMITH_DOCKER_COMPOSE_VERSION",
        "HOLOSMITH_MUSL_TOOLCHAIN_URL",
        "HOLOSMITH_MUSL_TOOLCHAIN_SHA256",
    ] {
        let value = compose_arg(&compose, name);
        assert!(!value.is_empty(), "{name} is empty");
        if name.ends_with("_IMAGE") {
            assert!(
                value.contains("@sha256:"),
                "{name} is not digest-pinned: {value}"
            );
        }
    }

    let services = [
        (
            "controller",
            "controller",
            "holosmith-controller:local",
            false,
        ),
        ("broker", "broker", "holosmith-broker:local", false),
        ("egress-proxy", "proxy", "holosmith-proxy:local", false),
        ("key-proxy", "proxy", "holosmith-proxy:local", false),
        ("mcp-proxy", "proxy", "holosmith-proxy:local", false),
        ("pinned-proxy", "proxy", "holosmith-proxy:local", false),
        ("cli", "cli", "holosmith:local", true),
        ("workspace", "workspace", "holosmith-workspace:local", true),
        ("updater", "updater", "holosmith-updater:local", true),
    ];
    for (name, target, image, profiled) in services {
        let block = service(&compose, name);
        assert!(
            block.contains(&format!("image: {image}\n")),
            "{name} does not use fixed image {image}:\n{block}"
        );
        assert!(block.contains("context: .\n"), "{name} context");
        assert!(
            block.contains("dockerfile: Dockerfile\n"),
            "{name} dockerfile"
        );
        assert!(
            block.contains(&format!("target: {target}\n")),
            "{name} target {target}:\n{block}"
        );
        assert!(block.contains("args: *build-args\n"), "{name} args");
        assert!(
            block.contains(&format!("container_name: {name}\n")),
            "{name} container_name"
        );
        assert_eq!(
            block.contains(&format!("profiles: [\"{name}\"]")),
            profiled,
            "{name} profile gate"
        );
    }

    // Fixed egress network, only the four proxies attached.
    assert!(compose.contains("networks:\n  egress:\n    name: egress\n"));
    for proxy in ["egress-proxy", "key-proxy", "mcp-proxy", "pinned-proxy"] {
        let block = service(&compose, proxy);
        assert!(block.contains("networks: [egress]\n"), "{proxy} network");
        assert!(
            block.contains("restart: unless-stopped\n"),
            "{proxy} restart"
        );
        assert!(block.contains("cap_drop: [ALL]\n"), "{proxy} cap_drop");
        assert!(
            block.contains("security_opt: [\"no-new-privileges:true\"]\n"),
            "{proxy} security"
        );
        assert!(!block.contains("healthcheck:"), "{proxy} has a healthcheck");
        assert!(
            has_strict_bind(
                &block,
                "/var/lib/holosmith/config.toml",
                "/var/lib/holosmith/config.toml",
            ),
            "{proxy} config mount"
        );
    }
    for proxy in ["key-proxy", "mcp-proxy"] {
        let block = service(&compose, proxy);
        assert!(
            has_strict_bind(
                &block,
                "/var/lib/holosmith/data/secrets",
                "/var/lib/holosmith/data/secrets",
            ),
            "{proxy} secrets mount"
        );
        assert!(block.contains("user: \"${HOLOSMITH_UID}:${HOLOSMITH_GID}\""));
    }
    for proxy in ["egress-proxy", "pinned-proxy"] {
        let block = service(&compose, proxy);
        assert!(!block.contains("data/secrets"), "{proxy} mounts secrets");
    }
    for (proxy, listen) in [
        ("egress-proxy", "0.0.0.0:3128"),
        ("key-proxy", "0.0.0.0:8080"),
        ("mcp-proxy", "0.0.0.0:8090"),
        ("pinned-proxy", "0.0.0.0:3129"),
    ] {
        let block = service(&compose, proxy);
        assert!(
            block.contains(&format!("\"{listen}\"")),
            "{proxy} listen {listen}:\n{block}"
        );
    }

    // Controller: host network, uid/gid, full root mount + config ro, git credentials ro, no Docker socket, healthcheck.
    let controller = service(&compose, "controller");
    for needle in [
        "network_mode: host\n",
        "user: \"${HOLOSMITH_UID}:${HOLOSMITH_GID}\"\n",
        "/var/lib/holosmith:/var/lib/holosmith\n",
        "${HOME}/.ssh:${HOME}/.ssh:ro\n",
        "${HOME}/.config/git:${HOME}/.config/git:ro\n",
        "command: [\"--config\", \"/var/lib/holosmith/config.toml\"]\n",
        "/usr/local/bin/holosmith-controller\", \"--config\", \"/var/lib/holosmith/config.toml\", \"--healthcheck\"",
    ] {
        assert!(
            controller.contains(needle),
            "controller lacks {needle:?}:\n{controller}"
        );
    }
    assert!(
        has_strict_bind(
            &controller,
            "/var/lib/holosmith/config.toml",
            "/var/lib/holosmith/config.toml",
        ) && has_strict_bind(&controller, "${HOME}/.gitconfig", "${HOME}/.gitconfig"),
        "controller config or gitconfig mount does not refuse a missing host path:\n{controller}"
    );
    assert!(
        !controller.contains("docker.sock"),
        "controller mounts the Docker socket:\n{controller}"
    );

    // Broker: no network, socket mounted, deployment checkout read-only, operator environment, helper/product binary,
    // healthcheck.
    let broker = service(&compose, "broker");
    for needle in [
        "network_mode: none\n",
        "user: \"${HOLOSMITH_UID}:${HOLOSMITH_GID}\"\n",
        "environment:\n      HOLOSMITH_DEPLOYMENT_ROOT: ${PWD}\n      HOME: ${HOME}\n",
        "/var/run/docker.sock:/var/run/docker.sock\n",
        "\"--helper\", \"/usr/local/bin/holosmith\", \"--product-binary\", \"/usr/local/bin/holosmith\"",
        "/usr/local/bin/holosmith-broker\", \"--config\", \"/var/lib/holosmith/config.toml\", \"--healthcheck\"",
    ] {
        assert!(
            broker.contains(needle),
            "broker lacks {needle:?}:\n{broker}"
        );
    }
    assert!(
        has_strict_bind(
            &broker,
            "/var/lib/holosmith/config.toml",
            "/var/lib/holosmith/config.toml",
        ) && has_strict_bind(&broker, "${PWD}", "/deployment"),
        "broker config or deployment checkout mount does not refuse a missing host path:\n{broker}"
    );

    let cli = service(&compose, "cli");
    for needle in [
        "network_mode: host\n",
        "user: \"${HOLOSMITH_UID}:${HOLOSMITH_GID}\"\n",
        "/var/lib/holosmith:/var/lib/holosmith\n",
        "/var/run/docker.sock:/var/run/docker.sock\n",
        "${HOME}/.ssh:${HOME}/.ssh:ro\n",
    ] {
        assert!(cli.contains(needle), "cli lacks {needle:?}:\n{cli}");
    }
    assert!(
        has_strict_bind(
            &cli,
            "/var/lib/holosmith/config.toml",
            "/var/lib/holosmith/config.toml",
        ) && has_strict_bind(&cli, "${HOME}/.gitconfig", "${HOME}/.gitconfig"),
        "cli config or gitconfig mount does not refuse a missing host path:\n{cli}"
    );
    let workspace = service(&compose, "workspace");
    for needle in [
        "network_mode: host\n",
        "user: \"${HOLOSMITH_UID}:${HOLOSMITH_GID}\"\n",
        "working_dir: ${PWD}\n",
        "entrypoint: [\"/bin/bash\"]\n",
        "${PWD}:${PWD}\n",
        "/var/run/docker.sock:/var/run/docker.sock\n",
    ] {
        assert!(
            workspace.contains(needle),
            "workspace lacks {needle:?}:\n{workspace}"
        );
    }
    // Updater: profile-gated build target only; the broker launches its own fixed ephemeral container.
    let updater = service(&compose, "updater");
    assert!(
        updater.contains("profiles: [\"updater\"]\n"),
        "updater profile gate:\n{updater}"
    );
    for forbidden in [
        "restart:",
        "volumes:",
        "network_mode:",
        "command:",
        "healthcheck:",
    ] {
        assert!(
            !updater.contains(forbidden),
            "updater service must not carry {forbidden}:\n{updater}"
        );
    }
}

#[test]
fn the_root_dockerfile_builds_the_six_targets_without_pinned_values_or_build_sh() {
    let dockerfile = read("Dockerfile");
    for target in [
        "controller",
        "broker",
        "proxy",
        "cli",
        "workspace",
        "updater",
    ] {
        assert!(
            dockerfile
                .lines()
                .any(|line| line.starts_with("FROM ") && line.ends_with(&format!(" AS {target}"))),
            "root Dockerfile has no {target} target"
        );
    }
    assert!(
        dockerfile.contains("FROM node:${HOLOSMITH_NODE_IMAGE} AS web-builder")
            && dockerfile.contains("RUN npm ci")
            && dockerfile.contains("RUN npm run build"),
        "web-builder does not build the web app directly with npm"
    );
    assert!(
        dockerfile.contains("FROM rust:${HOLOSMITH_RUST_IMAGE} AS rust-builder")
            && dockerfile
                .contains("cargo build --locked --release --target x86_64-unknown-linux-musl --workspace --bins"),
        "rust-builder does not build the static workspace binaries"
    );
    assert!(
        !dockerfile.contains("scripts/build.sh") && !dockerfile.contains("scripts/build-web.sh"),
        "root Dockerfile must build web and Rust directly, not call scripts/build.sh"
    );
    assert!(
        dockerfile.contains("HOLOSMITH_REQUIRE_WEB=1"),
        "rust-builder does not require the built web app"
    );
    // Workspace carries the toolchain and exports every pin as ENV.
    for name in [
        "HOLOSMITH_RUST_IMAGE",
        "HOLOSMITH_NODE_IMAGE",
        "HOLOSMITH_ALPINE_IMAGE",
        "HOLOSMITH_DEBIAN_IMAGE",
        "HOLOSMITH_PI_VERSION",
        "HOLOSMITH_SUBAGENTS_VERSION",
        "HOLOSMITH_DOCKER_CE_VERSION",
        "HOLOSMITH_DOCKER_CLI_VERSION",
        "HOLOSMITH_CONTAINERD_VERSION",
        "HOLOSMITH_DOCKER_BUILDX_VERSION",
        "HOLOSMITH_DOCKER_COMPOSE_VERSION",
        "HOLOSMITH_MUSL_TOOLCHAIN_URL",
        "HOLOSMITH_MUSL_TOOLCHAIN_SHA256",
    ] {
        assert!(
            dockerfile.contains(&format!("{name}=${{{name}}}")),
            "workspace ENV misses {name}"
        );
    }
    for needle in [
        "COPY --from=rust-builder /usr/local/rustup /usr/local/rustup",
        "COPY --from=rust-builder /usr/local/cargo /usr/local/cargo",
        "COPY --from=rust-builder /opt/x86_64-linux-musl-cross /opt/x86_64-linux-musl-cross",
        "ENTRYPOINT [\"/bin/bash\"]",
    ] {
        assert!(dockerfile.contains(needle), "workspace lacks {needle}");
    }
    let updater_at = dockerfile
        .find(" AS updater\n")
        .expect("root Dockerfile has no updater target");
    let updater = &dockerfile[updater_at..];
    let updater_end = updater.find("\nFROM ").unwrap_or(updater.len());
    let updater = &updater[..updater_end];
    for needle in [
        "COPY --from=rust-builder /src/target/x86_64-unknown-linux-musl/release/holosmith-updater /usr/local/bin/holosmith-updater",
        "ENTRYPOINT [\"/usr/local/bin/holosmith-updater\"]",
        "\"docker-ce-cli=${HOLOSMITH_DOCKER_CLI_VERSION}\"",
        "\"docker-buildx-plugin=${HOLOSMITH_DOCKER_BUILDX_VERSION}\"",
        "\"docker-compose-plugin=${HOLOSMITH_DOCKER_COMPOSE_VERSION}\"",
        "ca-certificates",
        " git ",
        " tar ",
        "apt-get purge -y --auto-remove curl",
    ] {
        assert!(
            updater.contains(needle),
            "updater target lacks {needle}:\n{updater}"
        );
    }
    // No literal pinned value appears in the Dockerfile; only ARG/ENV names.
    let compose = read("compose.yaml");
    for name in [
        "HOLOSMITH_RUST_IMAGE",
        "HOLOSMITH_NODE_IMAGE",
        "HOLOSMITH_ALPINE_IMAGE",
        "HOLOSMITH_DEBIAN_IMAGE",
        "HOLOSMITH_PI_VERSION",
        "HOLOSMITH_SUBAGENTS_VERSION",
        "HOLOSMITH_DOCKER_CE_VERSION",
        "HOLOSMITH_DOCKER_CLI_VERSION",
        "HOLOSMITH_CONTAINERD_VERSION",
        "HOLOSMITH_DOCKER_BUILDX_VERSION",
        "HOLOSMITH_DOCKER_COMPOSE_VERSION",
        "HOLOSMITH_MUSL_TOOLCHAIN_URL",
        "HOLOSMITH_MUSL_TOOLCHAIN_SHA256",
    ] {
        let value = compose_arg(&compose, name);
        assert!(
            !dockerfile.contains(&value),
            "root Dockerfile repeats pinned value {name}={value}"
        );
    }
    assert!(
        !dockerfile.contains("@sha256:"),
        "root Dockerfile repeats a digest"
    );
}

#[test]
fn operator_files_and_embedded_recipes_are_in_place() {
    let env = read(".env.example");
    let keys: Vec<&str> = env
        .lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
        .collect();
    assert_eq!(keys, ["HOLOSMITH_UID=", "HOLOSMITH_GID="]);
    assert!(read(".gitignore").contains("/.env\n"));

    let dockerignore = read(".dockerignore");
    for entry in [
        "target",
        "dist",
        "toolchains",
        "web/node_modules",
        "web/dist",
        ".git",
        ".pi",
    ] {
        assert!(
            dockerignore.lines().any(|line| line.trim() == entry),
            ".dockerignore does not exclude {entry}"
        );
    }
    for kept in ["crates", "web", "compose.yaml"] {
        assert!(
            !dockerignore.lines().any(|line| line.trim() == kept),
            ".dockerignore excludes {kept}"
        );
    }

    assert!(
        !repo_root()
            .join("crates/holosmith-broker/images/proxy.Dockerfile")
            .exists(),
        "proxy.Dockerfile still exists"
    );
    let base = read("crates/holosmith-broker/images/base.Dockerfile");
    assert!(base.contains("ARG HOLOSMITH_NODE_IMAGE"));
    assert!(!base.contains("@sha256:"));
    let session = read("docker/Dockerfile");
    for name in [
        "HOLOSMITH_DOCKER_CE_VERSION",
        "HOLOSMITH_DOCKER_CLI_VERSION",
        "HOLOSMITH_CONTAINERD_VERSION",
        "HOLOSMITH_DOCKER_BUILDX_VERSION",
        "HOLOSMITH_DOCKER_COMPOSE_VERSION",
        "HOLOSMITH_MUSL_TOOLCHAIN_URL",
        "HOLOSMITH_MUSL_TOOLCHAIN_SHA256",
    ] {
        assert!(
            session
                .lines()
                .any(|line| line.trim() == format!("ARG {name}")),
            "docker/Dockerfile lacks ARG {name}"
        );
    }
    let musl_sha256 = compose_arg(&read("compose.yaml"), "HOLOSMITH_MUSL_TOOLCHAIN_SHA256");
    assert!(
        !session.contains("@sha256:") && !session.contains(musl_sha256.as_str()),
        "docker/Dockerfile repeats a pinned digest"
    );
}
