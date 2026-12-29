//! compose.yaml's top-level `x-build-args` is the one tracked copy of every pinned builder image and build input.
//! Dockerfiles declare ARG names and repeat no values, the three retired pin files are gone, and the binary's pins
//! equal compose's values.

use std::path::{Path, PathBuf};
use std::process::Command;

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

/// One value from compose.yaml's top-level x-build-args anchor.
fn compose_arg(name: &str) -> String {
    let text = read("compose.yaml");
    let mut inside = false;
    for line in text.lines() {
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

const SCRUBBED: &[&str] = &["compose.yaml", "Cargo.lock", "pins/pinned-hosts.txt"];

fn tracked_files(root: &Path) -> Option<Vec<String>> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "-z"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let listed = String::from_utf8(output.stdout).ok()?;
    Some(
        listed
            .split('\0')
            .filter(|path| !path.is_empty())
            .map(str::to_string)
            .collect(),
    )
}

fn walk_files(root: &Path) -> Vec<String> {
    const SKIPPED: [&str; 5] = [".git", "target", "dist", "node_modules", "toolchains"];
    let mut files = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if SKIPPED.contains(&name.as_str()) {
                continue;
            }
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                pending.push(path);
            } else if file_type.is_file()
                && let Ok(relative) = path.strip_prefix(root)
            {
                files.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    files
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

fn all_files() -> Vec<String> {
    let root = repo_root();
    let files = tracked_files(&root).unwrap_or_else(|| walk_files(&root));
    assert!(!files.is_empty(), "no files to search under {root:?}");
    files
}

#[test]
fn the_three_retired_pin_files_are_gone_and_only_pinned_hosts_remains() {
    for path in ["pins/pi.txt", "pins/rust.txt", "pins/subagents.txt"] {
        assert!(!repo_root().join(path).exists(), "{path} still exists");
    }
    let mut entries: Vec<String> = std::fs::read_dir(repo_root().join("pins"))
        .expect("pins/ is readable")
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    entries.sort();
    assert_eq!(entries, ["pinned-hosts.txt"]);
}

#[test]
fn the_embedded_pins_are_the_compose_values() {
    for (name, value) in [
        (
            "HOLOSMITH_PI_VERSION",
            holosmith_controller::pins::pi_version(),
        ),
        (
            "HOLOSMITH_SUBAGENTS_VERSION",
            holosmith_controller::pins::subagents_version(),
        ),
        (
            "HOLOSMITH_FD_FIND_VERSION",
            holosmith_controller::pins::fd_find_version(),
        ),
        (
            "HOLOSMITH_RIPGREP_VERSION",
            holosmith_controller::pins::ripgrep_version(),
        ),
        (
            "HOLOSMITH_RUST_IMAGE",
            holosmith_controller::pins::rust_image(),
        ),
        (
            "HOLOSMITH_NODE_IMAGE",
            holosmith_controller::pins::node_image(),
        ),
        (
            "HOLOSMITH_DOCKER_CE_VERSION",
            holosmith_controller::pins::docker_ce_version(),
        ),
        (
            "HOLOSMITH_DOCKER_CLI_VERSION",
            holosmith_controller::pins::docker_cli_version(),
        ),
        (
            "HOLOSMITH_CONTAINERD_VERSION",
            holosmith_controller::pins::containerd_version(),
        ),
        (
            "HOLOSMITH_DOCKER_BUILDX_VERSION",
            holosmith_controller::pins::docker_buildx_version(),
        ),
        (
            "HOLOSMITH_DOCKER_COMPOSE_VERSION",
            holosmith_controller::pins::docker_compose_version(),
        ),
        (
            "HOLOSMITH_MUSL_TOOLCHAIN_URL",
            holosmith_controller::pins::musl_toolchain_url(),
        ),
        (
            "HOLOSMITH_MUSL_TOOLCHAIN_SHA256",
            holosmith_controller::pins::musl_toolchain_sha256(),
        ),
    ] {
        assert_eq!(value, compose_arg(name), "{name}");
    }
    // Shape checks: versions are numeric triples, digests are 64 lowercase hex characters.
    for version in [
        holosmith_controller::pins::pi_version(),
        holosmith_controller::pins::subagents_version(),
    ] {
        let fields: Vec<&str> = version.split('.').collect();
        assert_eq!(fields.len(), 3, "{version}");
        assert!(
            fields
                .iter()
                .all(|field| !field.is_empty() && field.bytes().all(|b| b.is_ascii_digit())),
            "{version}"
        );
    }
    let mut images = vec![
        holosmith_controller::pins::rust_image().to_string(),
        holosmith_controller::pins::node_image().to_string(),
        compose_arg("HOLOSMITH_ALPINE_IMAGE"),
        compose_arg("HOLOSMITH_DEBIAN_IMAGE"),
        compose_arg("HOLOSMITH_CADDY_IMAGE"),
    ];
    for image in images.drain(..) {
        let (_, digest) = image
            .rsplit_once("@sha256:")
            .unwrap_or_else(|| panic!("{image} is not digest-pinned"));
        assert_eq!(digest.len(), 64, "{image}");
        assert!(
            digest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
            "{image}"
        );
    }
    let sha = holosmith_controller::pins::musl_toolchain_sha256();
    assert_eq!(sha.len(), 64, "{sha}");
    assert!(
        sha.bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "{sha}"
    );
    assert!(
        holosmith_controller::pins::musl_toolchain_url().starts_with("https://musl.cc/"),
        "{}",
        holosmith_controller::pins::musl_toolchain_url()
    );
    let whisper_url = compose_arg("HOLOSMITH_WHISPER_CRATE_URL");
    assert!(
        whisper_url.starts_with("https://static.crates.io/"),
        "{whisper_url}"
    );
    let rocm_image = compose_arg("HOLOSMITH_ROCM_IMAGE");
    let (rocm_name, rocm_digest) = rocm_image
        .rsplit_once("@sha256:")
        .unwrap_or_else(|| panic!("{rocm_image} is not digest-pinned"));
    assert!(rocm_name.starts_with("rocm/dev-ubuntu-"), "{rocm_image}");
    assert_eq!(rocm_digest.len(), 64, "{rocm_image}");
    assert!(
        rocm_digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "{rocm_image}"
    );
    let whisper_sha = compose_arg("HOLOSMITH_WHISPER_CRATE_SHA256");
    assert_eq!(whisper_sha.len(), 64, "{whisper_sha}");
    assert!(
        whisper_sha
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "{whisper_sha}"
    );
    let vulkan_headers_sha = compose_arg("HOLOSMITH_VULKAN_HEADERS_SHA256");
    assert_eq!(vulkan_headers_sha.len(), 64, "{vulkan_headers_sha}");
    assert!(
        vulkan_headers_sha
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "{vulkan_headers_sha}"
    );
}

#[test]
fn no_other_tracked_file_repeats_a_pinned_value() {
    let root = repo_root();
    let files = all_files();
    let values = [
        compose_arg("HOLOSMITH_PI_VERSION"),
        compose_arg("HOLOSMITH_SUBAGENTS_VERSION"),
        compose_arg("HOLOSMITH_FD_FIND_VERSION"),
        compose_arg("HOLOSMITH_RIPGREP_VERSION"),
        compose_arg("HOLOSMITH_MUSL_TOOLCHAIN_SHA256"),
        compose_arg("HOLOSMITH_WHISPER_CRATE_SHA256"),
        compose_arg("HOLOSMITH_VULKAN_HEADERS_SHA256"),
        compose_arg("HOLOSMITH_DOCKER_CE_VERSION"),
        compose_arg("HOLOSMITH_DOCKER_CLI_VERSION"),
        compose_arg("HOLOSMITH_CONTAINERD_VERSION"),
        compose_arg("HOLOSMITH_DOCKER_BUILDX_VERSION"),
        compose_arg("HOLOSMITH_DOCKER_COMPOSE_VERSION"),
        compose_arg("HOLOSMITH_CADDY_IMAGE"),
    ];
    let digests: Vec<String> = [
        "HOLOSMITH_RUST_IMAGE",
        "HOLOSMITH_NODE_IMAGE",
        "HOLOSMITH_ALPINE_IMAGE",
        "HOLOSMITH_DEBIAN_IMAGE",
        "HOLOSMITH_CADDY_IMAGE",
        "HOLOSMITH_ROCM_IMAGE",
    ]
    .iter()
    .map(|name| {
        compose_arg(name)
            .rsplit_once("@sha256:")
            .expect("digest-pinned")
            .1
            .to_string()
    })
    .collect();
    let mut offenders = Vec::new();
    for file in &files {
        if SCRUBBED.contains(&file.as_str()) {
            continue;
        }
        let bytes = std::fs::read(root.join(file)).unwrap_or_default();
        for value in &values {
            if contains(&bytes, value.as_bytes()) {
                offenders.push(format!("{file} repeats {value}"));
            }
        }
        for digest in &digests {
            if contains(&bytes, digest.as_bytes()) {
                offenders.push(format!("{file} repeats digest {digest}"));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "compose.yaml is the only tracked copy of the pins, but {offenders:#?}"
    );
}

/// The recipes that declare a rust stage: the root Compose image and this project's own session recipe.
const RUST_RECIPES: &[&str] = &["Dockerfile", "docker/Dockerfile"];

#[test]
fn every_recipe_with_a_rust_stage_takes_the_reference_from_the_compose_pin() {
    for &recipe in RUST_RECIPES {
        let text = read(recipe);
        let stage = format!(
            "FROM rust:${{{}}}",
            holosmith_broker::images::RUST_IMAGE_ARG
        );
        let declared_at = text
            .lines()
            .position(|line| line.trim().starts_with(&stage))
            .unwrap_or_else(|| panic!("{recipe} does not declare its rust stage as `{stage} ...`"));
        let argument = format!("ARG {}", holosmith_broker::images::RUST_IMAGE_ARG);
        let argument_at = text
            .lines()
            .position(|line| line.trim() == argument)
            .unwrap_or_else(|| panic!("{recipe} writes `{stage}` and declares no `{argument}`"));
        assert!(
            argument_at < declared_at,
            "{argument} is declared below its FROM in {recipe}"
        );
        let first_from = text
            .lines()
            .position(|line| line.trim_start().starts_with("FROM "))
            .expect("a recipe with a FROM");
        assert!(
            argument_at < first_from,
            "{argument} in {recipe} is not in global scope above the first FROM"
        );
    }
}

#[test]
fn the_dockerfiles_repeat_no_pinned_value_and_the_base_recipe_declares_its_node_image() {
    let base = read("crates/holosmith-broker/images/base.Dockerfile");
    let lines: Vec<&str> = base.lines().collect();
    let arg = lines
        .iter()
        .position(|line| line.trim() == "ARG HOLOSMITH_NODE_IMAGE")
        .expect("base recipe declares HOLOSMITH_NODE_IMAGE");
    let first_from = lines
        .iter()
        .position(|line| line.trim_start().starts_with("FROM "))
        .expect("base recipe has a FROM");
    assert!(
        arg < first_from,
        "node image ARG must be above the first FROM"
    );
    assert!(base.contains("FROM node:${HOLOSMITH_NODE_IMAGE}"));
    assert!(!base.contains("@sha256:"), "base recipe repeats a digest");

    let docker = read("Dockerfile");
    for name in [
        "HOLOSMITH_RUST_IMAGE",
        "HOLOSMITH_NODE_IMAGE",
        "HOLOSMITH_ALPINE_IMAGE",
        "HOLOSMITH_DEBIAN_IMAGE",
        "HOLOSMITH_CADDY_IMAGE",
        "HOLOSMITH_PI_VERSION",
        "HOLOSMITH_SUBAGENTS_VERSION",
        "HOLOSMITH_FD_FIND_VERSION",
        "HOLOSMITH_RIPGREP_VERSION",
        "HOLOSMITH_DOCKER_CE_VERSION",
        "HOLOSMITH_DOCKER_CLI_VERSION",
        "HOLOSMITH_CONTAINERD_VERSION",
        "HOLOSMITH_DOCKER_BUILDX_VERSION",
        "HOLOSMITH_DOCKER_COMPOSE_VERSION",
        "HOLOSMITH_MUSL_TOOLCHAIN_URL",
        "HOLOSMITH_MUSL_TOOLCHAIN_SHA256",
        "HOLOSMITH_WHISPER_CRATE_URL",
        "HOLOSMITH_WHISPER_CRATE_SHA256",
        "HOLOSMITH_VULKAN_HEADERS_URL",
        "HOLOSMITH_VULKAN_HEADERS_SHA256",
    ] {
        assert!(
            docker
                .lines()
                .any(|line| line.trim() == format!("ARG {name}")),
            "root Dockerfile does not declare ARG {name}"
        );
    }
    let session = read("docker/Dockerfile");
    for name in [
        "HOLOSMITH_RUST_IMAGE",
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
            "docker/Dockerfile does not declare ARG {name}"
        );
    }
    for file in [
        "Dockerfile",
        "docker/Dockerfile",
        "crates/holosmith-broker/images/base.Dockerfile",
    ] {
        let text = read(file);
        assert!(
            !text.contains("@sha256:"),
            "{file} repeats a pinned digest instead of declaring an ARG"
        );
        for value in [
            compose_arg("HOLOSMITH_PI_VERSION"),
            compose_arg("HOLOSMITH_SUBAGENTS_VERSION"),
            compose_arg("HOLOSMITH_FD_FIND_VERSION"),
            compose_arg("HOLOSMITH_RIPGREP_VERSION"),
            compose_arg("HOLOSMITH_MUSL_TOOLCHAIN_URL"),
            compose_arg("HOLOSMITH_MUSL_TOOLCHAIN_SHA256"),
            compose_arg("HOLOSMITH_WHISPER_CRATE_URL"),
            compose_arg("HOLOSMITH_WHISPER_CRATE_SHA256"),
            compose_arg("HOLOSMITH_VULKAN_HEADERS_URL"),
            compose_arg("HOLOSMITH_VULKAN_HEADERS_SHA256"),
            compose_arg("HOLOSMITH_ROCM_IMAGE"),
            compose_arg("HOLOSMITH_DOCKER_CE_VERSION"),
            compose_arg("HOLOSMITH_DOCKER_CLI_VERSION"),
            compose_arg("HOLOSMITH_CONTAINERD_VERSION"),
            compose_arg("HOLOSMITH_DOCKER_BUILDX_VERSION"),
            compose_arg("HOLOSMITH_DOCKER_COMPOSE_VERSION"),
            compose_arg("HOLOSMITH_CADDY_IMAGE"),
        ] {
            assert!(
                !text.contains(&value),
                "{file} repeats pinned value {value} instead of taking it as an ARG"
            );
        }
    }
}

#[test]
fn the_manifests_rust_floor_is_the_pins_major_minor() {
    let manifest = read("Cargo.toml");
    let floor = manifest
        .lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix("rust-version"))
        .and_then(|rest| rest.split_once('='))
        .map(|(_, value)| value.trim().trim_matches('"').to_string())
        .expect("Cargo.toml declares a rust-version floor");
    let pin = compose_arg("HOLOSMITH_RUST_IMAGE");
    let version = pin
        .split_once('-')
        .map_or(pin.as_str(), |(version, _)| version);
    let major_minor: Vec<&str> = version.split('.').take(2).collect();
    assert_eq!(
        major_minor.join("."),
        floor,
        "Cargo.toml's rust-version floor and the pinned rust base's version have drifted apart"
    );
}
