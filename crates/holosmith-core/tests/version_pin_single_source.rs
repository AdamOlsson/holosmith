//! The shared version and pins have one source each: `VERSION` and compose.yaml's `x-build-args` at the repository root.

use std::path::{Path, PathBuf};
use std::process::Command;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the repository root above the crate directory exists")
}

fn read(relative: &str) -> String {
    let path = repo_root().join(relative);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{} is readable: {error}", path.display()))
}

#[test]
fn core_version_is_the_root_version_file() {
    let contents = read("VERSION");
    assert_eq!(contents.lines().count(), 1, "VERSION is one line");
    assert_eq!(contents.trim(), holosmith_core::VERSION);
    assert_eq!(holosmith_core::VERSION.split_whitespace().count(), 1);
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

#[test]
fn core_pins_are_compose_build_args() {
    for (name, value) in [
        ("HOLOSMITH_PI_VERSION", holosmith_core::pins::pi_version()),
        (
            "HOLOSMITH_SUBAGENTS_VERSION",
            holosmith_core::pins::subagents_version(),
        ),
        (
            "HOLOSMITH_FD_FIND_VERSION",
            holosmith_core::pins::fd_find_version(),
        ),
        (
            "HOLOSMITH_RIPGREP_VERSION",
            holosmith_core::pins::ripgrep_version(),
        ),
        ("HOLOSMITH_RUST_IMAGE", holosmith_core::pins::rust_image()),
        ("HOLOSMITH_NODE_IMAGE", holosmith_core::pins::node_image()),
        (
            "HOLOSMITH_DOCKER_CE_VERSION",
            holosmith_core::pins::docker_ce_version(),
        ),
        (
            "HOLOSMITH_DOCKER_CLI_VERSION",
            holosmith_core::pins::docker_cli_version(),
        ),
        (
            "HOLOSMITH_CONTAINERD_VERSION",
            holosmith_core::pins::containerd_version(),
        ),
        (
            "HOLOSMITH_DOCKER_BUILDX_VERSION",
            holosmith_core::pins::docker_buildx_version(),
        ),
        (
            "HOLOSMITH_DOCKER_COMPOSE_VERSION",
            holosmith_core::pins::docker_compose_version(),
        ),
        (
            "HOLOSMITH_MUSL_TOOLCHAIN_URL",
            holosmith_core::pins::musl_toolchain_url(),
        ),
        (
            "HOLOSMITH_MUSL_TOOLCHAIN_SHA256",
            holosmith_core::pins::musl_toolchain_sha256(),
        ),
    ] {
        assert_eq!(value, compose_arg(name), "{name}");
    }
}

#[test]
fn the_three_retired_pin_files_are_gone() {
    for path in ["pins/pi.txt", "pins/rust.txt", "pins/subagents.txt"] {
        assert!(!repo_root().join(path).exists(), "{path} still exists");
    }
}

#[test]
fn no_crate_reads_the_cargo_package_version() {
    const GUARD: &str = "crates/holosmith-core/tests/version_pin_single_source.rs";
    const READ: &[u8] = b"env!(\"CARGO_PKG_VERSION\")";
    let root = repo_root();
    let files = tracked_files(&root).unwrap_or_else(|| walk_files(&root));
    assert!(!files.is_empty(), "no files to search under {root:?}");
    let mut offenders: Vec<&str> = files
        .iter()
        .filter(|file| *file != GUARD)
        .filter(|file| file.ends_with(".rs"))
        .filter(|file| {
            std::fs::read(root.join(file))
                .is_ok_and(|bytes| bytes.windows(READ.len()).any(|window| window == READ))
        })
        .map(String::as_str)
        .collect();
    offenders.sort_unstable();
    assert!(
        offenders.is_empty(),
        "{offenders:?} read env!(\"CARGO_PKG_VERSION\"); holosmith_core::VERSION is the one version reader"
    );
}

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
    const SKIPPED: [&str; 4] = [".git", "target", "dist", "node_modules"];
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
