//! The binary's `version` output contract: five human lines, or one line of JSON.

use std::fs;
use std::process::{Command, Output};

fn holosmith(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_holosmith"))
        .args(args)
        .output()
        .expect("the test binary path from CARGO_BIN_EXE_holosmith runs")
}

fn stdout_of(output: &Output) -> String {
    assert!(
        output.status.success(),
        "exit status {:?}, stderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout.clone()).expect("stdout is UTF-8")
}

#[test]
fn version_prints_five_key_value_lines_and_exits_zero() {
    let stdout = stdout_of(&holosmith(&["version"]));
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 5, "expected five lines, got {stdout:?}");
    assert_eq!(lines[0], format!("version {}", holosmith_cli::VERSION));
    assert!(
        lines[1]
            .strip_prefix("git_tag ")
            .is_some_and(|tag| !tag.is_empty()),
        "expected a non-empty git_tag line, got {:?}",
        lines[1]
    );
    assert!(
        lines[2]
            .strip_prefix("commit ")
            .is_some_and(|commit| !commit.is_empty()),
        "expected a non-empty commit line, got {:?}",
        lines[2]
    );
    assert_eq!(
        lines[3],
        format!("pi_version {}", holosmith_cli::pins::pi_version())
    );
    assert_eq!(
        lines[4],
        format!("schema_version {}", holosmith_cli::schema::SCHEMA_VERSION)
    );
}

#[test]
fn json_prints_one_line_with_the_contract_keys() {
    let stdout = stdout_of(&holosmith(&["version", "--json"]));
    assert_eq!(
        stdout.lines().count(),
        1,
        "expected one line, got {stdout:?}"
    );
    assert!(stdout.ends_with('\n'), "expected a trailing newline");

    let value: serde_json::Value = serde_json::from_str(&stdout).expect("stdout is valid JSON");
    let object = value.as_object().expect("a JSON object");
    let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "commit",
            "git_tag",
            "pi_version",
            "schema_version",
            "sqlite",
            "target",
            "version"
        ]
    );
    assert_eq!(object["version"], serde_json::json!(holosmith_cli::VERSION));
    assert!(
        object["commit"]
            .as_str()
            .is_some_and(|commit| !commit.is_empty()),
        "commit must be a non-empty string"
    );
    assert_eq!(
        object["pi_version"],
        serde_json::json!(holosmith_cli::pins::pi_version())
    );
    assert_eq!(
        object["schema_version"],
        serde_json::json!(holosmith_cli::schema::SCHEMA_VERSION)
    );
    assert!(
        object["target"].as_str().is_some_and(|t| !t.is_empty()),
        "target must be a non-empty string"
    );
    assert!(
        object["sqlite"]
            .as_str()
            .is_some_and(|v| v.split('.').count() == 3),
        "sqlite must be a version string like 3.50.2"
    );
}

#[test]
fn json_schema_version_is_the_schema_constant() {
    // The constant the binary reports without opening a database is the schema constant, and it writes
    // nothing on the way (ADR-0202).
    let dir = std::env::temp_dir().join(format!("holosmith-version-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("the temp directory is creatable");
    let output = Command::new(env!("CARGO_BIN_EXE_holosmith"))
        .args(["version", "--json"])
        .current_dir(&dir)
        .output()
        .expect("the binary runs");
    let stdout = stdout_of(&output);
    let value: serde_json::Value = serde_json::from_str(&stdout).expect("stdout is valid JSON");
    assert_eq!(
        value["schema_version"],
        serde_json::json!(holosmith_cli::schema::SCHEMA_VERSION)
    );
    let left: Vec<String> = fs::read_dir(&dir)
        .expect("the directory is readable")
        .map(|entry| {
            entry
                .expect("a readable entry")
                .file_name()
                .to_string_lossy()
                .to_string()
        })
        .collect();
    let _ = fs::remove_dir_all(&dir);
    assert!(
        left.is_empty(),
        "version opened or created something: {left:?}"
    );
}

#[test]
fn unknown_subcommand_fails() {
    let output = holosmith(&["nonsense"]);
    assert!(
        !output.status.success(),
        "an unknown command must exit non-zero"
    );
}
