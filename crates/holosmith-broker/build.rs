//! Build facts the broker shares with the controller: the compiled target triple and the git tag.

use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=images");
    println!("cargo:rerun-if-env-changed=HOLOSMITH_GIT_TAG");
    println!(
        "cargo:rustc-env=HOLOSMITH_TARGET={}",
        std::env::var("TARGET").expect("cargo sets TARGET for every build script")
    );
    println!("cargo:rustc-env=HOLOSMITH_GIT_TAG={}", git_tag());
}

fn git_tag() -> String {
    if let Ok(from_env) = std::env::var("HOLOSMITH_GIT_TAG") {
        let from_env = from_env.trim();
        if !from_env.is_empty() {
            return from_env.to_string();
        }
    }
    Command::new("git")
        .args(["describe", "--tags", "--always", "--dirty"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .filter(|tag| !tag.is_empty())
        .unwrap_or_else(|| "unknown".to_string())
}
