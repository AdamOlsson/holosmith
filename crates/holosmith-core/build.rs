//! The core library's build script: the one reader of the repository's `VERSION` file and of compose.yaml's
//! x-build-args pins that module embeds.

use std::collections::BTreeMap;
use std::path::PathBuf;

/// The runtime pins the binary carries, all from compose.yaml's x-build-args unless a build argument set them.
const PINS: &[&str] = &[
    "HOLOSMITH_RUST_IMAGE",
    "HOLOSMITH_NODE_IMAGE",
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
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../compose.yaml");
    println!("cargo:rerun-if-changed=../../VERSION");
    println!("cargo:rustc-env=HOLOSMITH_VERSION={}", version());

    let compose = compose_build_args();
    for name in PINS {
        println!("cargo:rerun-if-env-changed={name}");
        let value = match std::env::var(name) {
            Ok(value) if !value.trim().is_empty() => value.trim().to_string(),
            _ => match compose.get(*name) {
                Some(value) if !value.is_empty() => value.clone(),
                _ => {
                    println!(
                        "cargo::error=compose.yaml x-build-args names no {name}, and no {name} build argument was given"
                    );
                    std::process::exit(1);
                }
            },
        };
        println!("cargo:rustc-env={name}={value}");
    }
}

/// The repository root above this crate directory.
fn repo_root() -> PathBuf {
    PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"))
        .join("../..")
}

/// The top-level `x-build-args: &build-args` mapping from compose.yaml, read with a line scanner so no YAML
/// dependency is needed. Values are quoted strings in the file.
fn compose_build_args() -> BTreeMap<String, String> {
    let path = repo_root().join("compose.yaml");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| {
        println!(
            "cargo::error={} cannot be read ({error}): it is the one tracked source of the pinned build inputs",
            path.display()
        );
        std::process::exit(1);
    });
    let mut inside = false;
    let mut args = BTreeMap::new();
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
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, value)) = trimmed.split_once(':') else {
            continue;
        };
        let value = value
            .split('#')
            .next()
            .unwrap_or_default()
            .trim()
            .trim_matches('"')
            .trim_matches('\'');
        args.insert(key.trim().to_string(), value.to_string());
    }
    args
}

/// The version this build reports, read out of `VERSION` at the repository root — the one copy of it.
///
/// `Cargo.toml` carries `0.0.0` as a placeholder instead, and that is load-bearing rather than tidy: a real version
/// there lands in `Cargo.lock`, whose digest `scripts/check-crate-set.sh` compares with the crate set this project's
/// image vendors — so a bump would read as a stale image and become the one edit this tree cannot promote. A file of
/// its own is in nobody's digest.
///
/// The two refusals are the two ways a value here would reach a tag that cannot exist: no file at all (a source copy
/// that dropped it), and a file holding anything but one token (a newline would reach `version --json` and the
/// product images' tags). Both stop the build, because the alternative is a binary that reports a version nothing
/// agrees with.
fn version() -> String {
    let path = repo_root().join("VERSION");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| {
        println!(
            "cargo::error={} cannot be read ({error}): it is the one copy of the version this build reports",
            path.display()
        );
        std::process::exit(1);
    });
    let version = text.trim();
    if version.is_empty() || version.split_whitespace().count() != 1 {
        println!(
            "cargo::error={} must hold one version on one line, and holds {text:?}",
            path.display()
        );
        std::process::exit(1);
    }
    version.to_string()
}
