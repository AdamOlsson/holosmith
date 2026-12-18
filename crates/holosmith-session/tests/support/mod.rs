//! Shared scratch helpers for the session-helper process tests.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

pub struct Scratch(pub PathBuf);

impl Scratch {
    #[allow(dead_code)]
    pub fn new(label: &str) -> Self {
        Self::in_dir(&std::env::temp_dir(), label)
    }

    #[allow(dead_code)]
    pub fn in_dir(parent: &Path, label: &str) -> Self {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        std::fs::create_dir_all(parent).expect("scratch parent directory");
        let path = parent.join(format!(
            "hs-session-{label}-{}-{number}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("scratch directory");
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    #[allow(dead_code)]
    pub fn write_executable(&self, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt as _;
        let path = self.0.join(name);
        std::fs::write(&path, body).expect("script written");
        let mut permissions = std::fs::metadata(&path)
            .expect("script metadata")
            .permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).expect("script executable");
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
