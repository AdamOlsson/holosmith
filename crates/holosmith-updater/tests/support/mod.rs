//! Shared fixtures for the updater process tests: a real git repository and a stand-in `docker` CLI.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use holosmith_updater::{Deployment, Report};

pub const HOME_SENTINEL: &str = "/sentinel/home";
pub const PWD_SENTINEL: &str = "/sentinel/pwd";

static NEXT: AtomicU64 = AtomicU64::new(0);

fn unique_path(label: &str) -> PathBuf {
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "hs-updater-{label}-{}-{number}",
        std::process::id()
    ))
}

/// A real git repository under the temp directory, removed on drop.
pub struct TempTree {
    path: PathBuf,
}

impl TempTree {
    pub fn new(label: &str) -> Self {
        Self::new_at(unique_path(label))
    }

    pub fn new_at(path: PathBuf) -> Self {
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("temp tree");
        let tree = Self { path };
        tree.git(&["init", "--quiet", "-b", "master"]);
        tree.git(&["config", "user.name", "Updater Test"]);
        tree.git(&["config", "user.email", "updater@example.invalid"]);
        tree.git(&["config", "commit.gpgsign", "false"]);
        tree
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .args(args)
            .current_dir(&self.path)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .expect("git runs");
        assert!(
            output.status.success(),
            "git {args:?} failed: status={} stderr={}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    pub fn write(&self, name: &str, content: &str) {
        fs::write(self.path.join(name), content).expect("test file written");
    }

    pub fn write_env(&self, content: &str) {
        self.write(".env", content);
    }

    #[allow(dead_code)]
    pub fn commit_all(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "--quiet", "-m", message]);
        self.git(&["rev-parse", "HEAD"])
    }

    #[allow(dead_code)]
    pub fn commit_file(&self, name: &str, content: &str, message: &str) -> String {
        self.write(name, content);
        self.commit_all(message)
    }

    pub fn branch(&self, name: &str) {
        self.git(&["checkout", "--quiet", "-b", name]);
    }

    #[allow(dead_code)]
    pub fn checkout(&self, name: &str) {
        self.git(&["checkout", "--quiet", name]);
    }

    pub fn rename_branch(&self, from: &str, to: &str) {
        self.git(&["branch", "-m", from, to]);
    }
}

impl Drop for TempTree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// The stand-in `docker` executable and its marker directory.
pub struct FakeDocker {
    root: PathBuf,
    markers: PathBuf,
    shim_dir: PathBuf,
}

const SHIM: &str = r#"#!/bin/sh
dir="$FAKE_DOCKER_DIR"
if [ -z "$dir" ]; then
  echo "FAKE_DOCKER_DIR not set" >&2
  exit 90
fi
cwd="$(pwd -P)"
home_env="$(tr '\000' '\n' < "/proc/$$/environ" | sed -n 's/^HOME=//p')"
pwd_env="$(tr '\000' '\n' < "/proc/$$/environ" | sed -n 's/^PWD=//p')"
{
  printf 'argv='
  for arg in "$@"; do printf '[%s]' "$arg"; done
  printf ' cwd=%s home=%s pwd=%s\n' "$cwd" "$home_env" "$pwd_env"
} >> "$dir/calls.log"
{
  printf 'cwd=%s' "$cwd"
  for file in marker.txt state.txt .env compose.yaml other.txt dirty.txt untracked.txt; do
    if [ -f "$cwd/$file" ]; then
      printf ' %s=' "$file"
      tr '\n' ';' < "$cwd/$file"
    else
      printf ' %s=<absent>' "$file"
    fi
  done
  printf '\n'
} >> "$dir/captures.log"
if [ "$1" = "compose" ]; then
  shift
  while [ "$#" -gt 0 ]; do
    case "$1" in
      -f) shift 2 ;;
      *) break ;;
    esac
  done
  case "$1" in
    --profile)
      if [ -f "$dir/fail_updater_build" ]; then
        echo "updater image build failed" >&2
        exit 1
      fi
      if [ -f "$dir/fail_rollback_build" ] && [ -f "$dir/up_failed" ]; then
        echo "rollback image build failed" >&2
        exit 1
      fi
      echo "updater image built"
      exit 0
      ;;
    up)
      n=0
      if [ -f "$dir/up_count" ]; then
        n="$(cat "$dir/up_count")"
      fi
      n=$((n + 1))
      echo "$n" > "$dir/up_count"
      if [ "$n" -eq 1 ]; then
        if [ -f "$dir/fail_up" ]; then
          touch "$dir/up_failed"
          echo "new stack up failed" >&2
          exit 1
        fi
      elif [ -f "$dir/fail_rollback_up" ]; then
        echo "rollback stack up failed" >&2
        exit 1
      fi
      touch "$dir/up_done"
      echo "compose up completed"
      exit 0
      ;;
    logs)
      if [ -f "$dir/fail_logs" ]; then
        echo "compose logs unavailable" >&2
        exit 1
      fi
      echo "controller-log-line"
      echo "broker-log-line"
      exit 0
      ;;
    *)
      echo "fake docker: unknown compose invocation: $*" >&2
      exit 2
      ;;
  esac
fi
if [ "$1" = "inspect" ]; then
  if [ "$2" = "--format" ] && [ "$3" = "{{.Id}}" ] && [ "$4" = "controller" ]; then
    if [ ! -f "$dir/up_done" ]; then
      if [ -f "$dir/fail_old_controller_id" ]; then
        echo "No such object: controller" >&2
        exit 1
      fi
      if [ -f "$dir/empty_old_controller_id" ]; then
        exit 0
      fi
    fi
    if [ -f "$dir/missing_controller_id" ]; then
      echo "No such object: controller" >&2
      exit 1
    fi
    if [ -f "$dir/same_controller_id" ]; then
      echo "old-controller-id"
    elif [ -f "$dir/up_done" ]; then
      echo "new-controller-id"
    else
      echo "old-controller-id"
    fi
    exit 0
  fi
  if [ "$2" = "--format" ] && [ "$3" = "{{.State.Health.Status}}" ]; then
    service="$4"
    if [ -f "$dir/health_missing" ]; then
      echo "health status unavailable" >&2
      exit 1
    fi
    if [ "$service" = "controller" ] && [ -f "$dir/unhealthy_controller" ]; then
      echo "unhealthy"
      exit 0
    fi
    if [ "$service" = "broker" ] && [ -f "$dir/unhealthy_broker" ]; then
      echo "unhealthy"
      exit 0
    fi
    echo "healthy"
    exit 0
  fi
  echo "fake docker: unknown inspect invocation: $*" >&2
  exit 2
fi
echo "fake docker: unknown command: $*" >&2
exit 2
"#;

impl FakeDocker {
    pub fn new(label: &str) -> Self {
        let root = unique_path(&format!("fake-{label}"));
        let _ = fs::remove_dir_all(&root);
        let markers = root.join("markers");
        let shim_dir = root.join("shim-bin");
        fs::create_dir_all(&markers).expect("marker dir");
        fs::create_dir_all(&shim_dir).expect("shim dir");
        fs::write(root.join("config.toml"), "[dictation]\ngpu = \"off\"\n")
            .expect("default fixture config written");
        let script = shim_dir.join("docker");
        fs::write(&script, SHIM).expect("docker shim written");
        let mut permissions = fs::metadata(&script).expect("shim metadata").permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&script, permissions).expect("shim executable");
        Self {
            root,
            markers,
            shim_dir,
        }
    }

    pub fn update_dir(&self) -> PathBuf {
        self.root.join("update")
    }

    pub fn config_path(&self) -> PathBuf {
        self.root.join("config.toml")
    }

    pub fn write_config(&self, body: &str) {
        fs::write(self.config_path(), body).expect("fixture config written");
    }

    pub fn mark(&self, marker: &str) {
        fs::write(self.markers.join(marker), b"").expect("marker written");
    }

    pub fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_holosmith-updater"));
        let mut path = self.shim_dir.as_os_str().to_os_string();
        if let Some(existing) = std::env::var_os("PATH") {
            path.push(OsStr::new(":"));
            path.push(existing);
        }
        command.env("PATH", path);
        command.env("FAKE_DOCKER_DIR", &self.markers);
        command.env("HOME", HOME_SENTINEL);
        command.env("PWD", PWD_SENTINEL);
        command
    }

    pub fn run_update(&self, repo: &Path, update_dir: &Path) -> Output {
        self.run_update_with_config(repo, update_dir, &self.config_path())
    }

    pub fn run_update_with_config(&self, repo: &Path, update_dir: &Path, config: &Path) -> Output {
        self.command()
            .arg("--apply")
            .arg("--deploy-root")
            .arg(repo)
            .arg("--update-dir")
            .arg(update_dir)
            .arg("--config")
            .arg(config)
            .output()
            .expect("updater runs")
    }

    pub fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.markers.join("calls.log"))
            .map(|text| text.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }

    pub fn captures(&self) -> String {
        fs::read_to_string(self.markers.join("captures.log")).unwrap_or_default()
    }
}

impl Drop for FakeDocker {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub fn read_report(update_dir: &Path) -> Report {
    let raw = fs::read_to_string(update_dir.join("report.json")).expect("report.json");
    serde_json::from_str(&raw).expect("report.json parses")
}

pub fn read_deployment(update_dir: &Path) -> Deployment {
    let raw = fs::read_to_string(update_dir.join("deployment.json")).expect("deployment.json");
    serde_json::from_str(&raw).expect("deployment.json parses")
}

pub fn read_log(update_dir: &Path) -> String {
    fs::read_to_string(update_dir.join("update.log")).expect("update.log")
}

pub fn write_deployment(update_dir: &Path, commit: &str) {
    fs::create_dir_all(update_dir).expect("update dir");
    fs::write(
        update_dir.join("deployment.json"),
        format!("{{\n  \"commit\": \"{commit}\"\n}}\n"),
    )
    .expect("deployment state written");
}

pub fn assert_sentinel_environment(calls: &[String], update_dir: &Path) {
    assert!(!calls.is_empty(), "the stand-in docker was never called");
    let scratch = update_dir.join("scratch");
    for call in calls {
        assert!(
            call.contains(&format!(" home={HOME_SENTINEL} pwd={PWD_SENTINEL}")),
            "docker call did not receive HOME and PWD: {call}"
        );
        let cwd = call
            .split(" cwd=")
            .nth(1)
            .and_then(|rest| rest.split(" home=").next())
            .expect("cwd field");
        assert!(
            cwd.starts_with(scratch.to_str().expect("utf-8 update dir")),
            "docker ran outside the scratch tree ({scratch:?}): {call}"
        );
    }
}
