//! The fixed paths, names and bounds the updater runs with.

use std::fs;
use std::path::{Path, PathBuf};

/// Where the broker mounts the deployment checkout read-only.
pub const DEFAULT_DEPLOY_ROOT: &str = "/deploy";
/// Where the broker mounts the updater's report, state and log.
pub const DEFAULT_UPDATE_DIR: &str = "/var/lib/holosmith/data/update";
/// The fixed deployment layout config the updater reads for `[dictation] gpu` and the broker mounts read-only.
pub const DEFAULT_CONFIG: &str = "/var/lib/holosmith/config.toml";

pub(crate) const COMPOSE_FILE: &str = "compose.yaml";
pub(crate) const VULKAN_OVERLAY: &str = "compose.vulkan.yaml";
pub(crate) const ROCM_OVERLAY: &str = "compose.rocm.yaml";

pub(crate) const DEPLOYMENT_FILE: &str = "deployment.json";
pub(crate) const REPORT_FILE: &str = "report.json";
pub(crate) const LOG_FILE: &str = "update.log";
pub(crate) const SCRATCH_DIR: &str = "scratch";
pub(crate) const NEW_TREE: &str = "new";
pub(crate) const ROLLBACK_TREE: &str = "rollback";
pub(crate) const ENV_FILE: &str = ".env";

pub(crate) const MASTER_REF: &str = "refs/heads/master";
pub(crate) const WAIT_TIMEOUT: &str = "120";
pub(crate) const LOG_TAIL_LINES: &str = "200";
pub(crate) const TAIL_BYTES: usize = 8 * 1024;
pub(crate) const REASON_MAX_CHARS: usize = 300;

pub(crate) fn deployment_path(update_dir: &Path) -> PathBuf {
    update_dir.join(DEPLOYMENT_FILE)
}

pub(crate) fn report_path(update_dir: &Path) -> PathBuf {
    update_dir.join(REPORT_FILE)
}

pub(crate) fn log_path(update_dir: &Path) -> PathBuf {
    update_dir.join(LOG_FILE)
}

/// Removes `update_dir/scratch` on drop, so neither a successful run nor a failed one leaves a tree behind.
pub(crate) struct ScratchGuard {
    path: PathBuf,
}

impl ScratchGuard {
    /// Clears any scratch left by an earlier run and returns a guard for this run's scratch root.
    pub(crate) fn prepare(update_dir: &Path) -> Result<Self, String> {
        let path = update_dir.join(SCRATCH_DIR);
        match fs::remove_dir_all(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "cannot clear the updater scratch directory {}: {error}",
                    path.display()
                ));
            }
        }
        Ok(Self { path })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for ScratchGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_update_dir(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "hs-updater-paths-{label}-{}-{}",
            std::process::id(),
            std::thread::current().name().unwrap_or("test")
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("temp update dir");
        path
    }

    #[test]
    fn default_paths_and_file_names_are_fixed() {
        assert_eq!(DEFAULT_DEPLOY_ROOT, "/deploy");
        assert_eq!(DEFAULT_UPDATE_DIR, "/var/lib/holosmith/data/update");
        assert_eq!(DEFAULT_CONFIG, "/var/lib/holosmith/config.toml");
        assert_eq!(COMPOSE_FILE, "compose.yaml");
        assert_eq!(VULKAN_OVERLAY, "compose.vulkan.yaml");
        assert_eq!(ROCM_OVERLAY, "compose.rocm.yaml");
        let dir = Path::new("/var/lib/holosmith/data/update");
        assert_eq!(deployment_path(dir), dir.join("deployment.json"));
        assert_eq!(report_path(dir), dir.join("report.json"));
        assert_eq!(log_path(dir), dir.join("update.log"));
        assert_eq!(MASTER_REF, "refs/heads/master");
        assert_eq!(WAIT_TIMEOUT, "120");
        assert_eq!(LOG_TAIL_LINES, "200");
    }

    #[test]
    fn scratch_guard_clears_old_scratch_and_removes_its_tree_on_drop() {
        let dir = temp_update_dir("guard");
        let scratch = dir.join(SCRATCH_DIR);
        fs::create_dir_all(scratch.join("old")).expect("old scratch");
        fs::write(scratch.join("old/file"), b"stale").expect("old scratch file");
        {
            let guard = ScratchGuard::prepare(&dir).expect("guard prepared");
            assert!(!guard.path().exists(), "prepare clears stale scratch");
            fs::create_dir_all(guard.path().join("new")).expect("new scratch tree");
            fs::write(guard.path().join("new/file"), b"fresh").expect("new scratch file");
        }
        assert!(!scratch.exists(), "drop removes the scratch root");
        let _ = fs::remove_dir_all(&dir);
    }
}
