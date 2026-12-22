//! The machine settings the broker validates against and composes containers from.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use holosmith_core::config::Config;

use crate::policy::devices::DeviceCatalog;
use crate::policy::runtimes::RuntimeCatalog;

/// Facts a product image build labels the image with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductInfo {
    pub version: String,
    pub git_tag: String,
    pub pi_version: String,
}

impl ProductInfo {
    /// The artifact build facts for `binary`: the path, its SHA-256, and the product label facts.
    pub fn artifact(
        &self,
        binary: &std::path::Path,
    ) -> Result<crate::images::imagebuild::Artifact, String> {
        Ok(crate::images::imagebuild::Artifact {
            binary: binary.to_path_buf(),
            digest: crate::images::digest(binary)?,
            version: self.version.clone(),
            git_tag: self.git_tag.clone(),
            pi_version: self.pi_version.clone(),
        })
    }
}

impl Default for ProductInfo {
    fn default() -> Self {
        Self {
            version: holosmith_core::VERSION.to_string(),
            git_tag: option_env!("HOLOSMITH_GIT_TAG")
                .unwrap_or("unknown")
                .to_string(),
            pi_version: holosmith_core::pins::pi_version().to_string(),
        }
    }
}

/// The operator environment the broker received for the ephemeral updater.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateEnvironment {
    /// Host deployment checkout path (`HOLOSMITH_DEPLOYMENT_ROOT`, `${PWD}`), mounted at `/deploy`.
    pub deployment_root: PathBuf,
    /// The operator's host `HOME`, passed as the updater container's `HOME`.
    pub home: PathBuf,
}

/// One broker machine: the config, the host-visible file a session mounts as its helper, the source artifact the
/// product-image builds archive, the logical catalogs and the fixed paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub config: Config,
    /// The host-visible session-helper file a session's container mounts read-only and runs as `pty`.
    pub helper: PathBuf,
    /// The `holosmith` artifact the product-image builds archive as `/usr/local/bin/holosmith`.
    pub product_binary: PathBuf,
    /// Logical runtime names the machine maps to host Docker runtimes.
    pub runtimes: RuntimeCatalog,
    /// Logical device names the machine maps to approved host device bindings.
    pub devices: DeviceCatalog,
    /// Product image label facts.
    pub product: ProductInfo,
    /// The host Docker socket. No container a caller names may mount this path.
    pub docker_socket: PathBuf,
    /// Present when the broker was started with a validated deployment environment. `None` in unit tests
    /// that build `Settings::new`; `LaunchUpdater` refuses `update_unconfigured` in that state.
    pub update: Option<UpdateEnvironment>,
}

impl Settings {
    /// The machine settings for `config`, mounting `helper` as the session helper.
    pub fn new(config: Config, helper: PathBuf) -> Self {
        let runtimes = RuntimeCatalog::from_config(&config);
        let devices = DeviceCatalog::from_config(&config);
        Self {
            config,
            product_binary: helper.clone(),
            helper,
            runtimes,
            devices,
            product: ProductInfo::default(),
            docker_socket: PathBuf::from("/var/run/docker.sock"),
            update: None,
        }
    }

    /// Use `product_binary` as the binary the product images archive.
    pub fn with_product_binary(mut self, path: PathBuf) -> Self {
        self.product_binary = path;
        self
    }

    /// Provide the operator deployment environment the ephemeral updater receives.
    pub fn with_update_environment(mut self, deployment_root: PathBuf, home: PathBuf) -> Self {
        self.update = Some(UpdateEnvironment {
            deployment_root,
            home,
        });
        self
    }

    /// The data root's `<data>/images/<repository>.log` path for `image`.
    pub fn image_log(&self, image: &str) -> PathBuf {
        crate::images::imagebuild::log_path(&self.config.data_root, image)
    }

    /// The artifact facts a broker product build archives: the explicit product binary, its digest, and this
    /// machine's product label facts.
    pub fn product_artifact(&self) -> Result<crate::images::imagebuild::Artifact, String> {
        self.product.artifact(&self.product_binary)
    }
}

/// Copy `source` to the one host-visible helper path under `data_root` and answer that path.
///
/// The paragraph on [`holosmith_core::container::session_helper_path`] says why the helper lives under the shared data
/// root. The copy lands under a temporary name in the same directory and is renamed over the destination, so a reader
/// sees either the previous helper or the complete new one and a session never mounts a partial executable. The file
/// is executable for the data root's owner, which is the account sessions run as.
pub fn stage_session_helper(data_root: &Path, source: &Path) -> Result<PathBuf, String> {
    if !source.is_file() {
        return Err(format!(
            "the session helper {} is not a file",
            source.display()
        ));
    }
    let destination = holosmith_core::container::session_helper_path(data_root);
    if source == destination {
        return Ok(destination);
    }
    let parent = destination.parent().ok_or_else(|| {
        format!(
            "the session helper path {} has no parent directory",
            destination.display()
        )
    })?;
    std::fs::create_dir_all(parent).map_err(|error| {
        format!(
            "the session helper directory {} could not be created ({error})",
            parent.display()
        )
    })?;
    static ATTEMPT: AtomicU64 = AtomicU64::new(0);
    let partial = parent.join(format!(
        ".holosmith-helper-{}-{}.tmp",
        std::process::id(),
        ATTEMPT.fetch_add(1, Ordering::Relaxed)
    ));
    let staged = (|| -> std::io::Result<()> {
        use std::os::unix::fs::PermissionsExt as _;
        let mut input = std::fs::File::open(source)?;
        let mut output = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&partial)?;
        output.set_permissions(std::fs::Permissions::from_mode(0o755))?;
        std::io::copy(&mut input, &mut output)?;
        drop(output);
        std::fs::rename(&partial, &destination)
    })();
    if let Err(error) = staged {
        let _ = std::fs::remove_file(&partial);
        return Err(format!(
            "the session helper {} could not be staged at {} ({error})",
            source.display(),
            destination.display()
        ));
    }
    Ok(destination)
}

/// Resolve an explicit artifact path, refusing the broker binary itself, or fall back to the sibling release binary.
pub fn resolve_artifact(
    broker_exe: &std::path::Path,
    explicit: Option<PathBuf>,
    flag: &str,
    name: &str,
) -> Result<PathBuf, String> {
    match explicit {
        Some(path) => {
            let same = path == broker_exe
                || match (
                    std::fs::canonicalize(&path),
                    std::fs::canonicalize(broker_exe),
                ) {
                    (Ok(a), Ok(b)) => a == b,
                    _ => false,
                };
            if same {
                return Err(format!(
                    "{flag} names the broker binary {}, which has neither pty nor proxy subcommands",
                    broker_exe.display()
                ));
            }
            if path.is_file() {
                Ok(path)
            } else {
                Err(format!(
                    "{flag} names {}, which is not a file",
                    path.display()
                ))
            }
        }
        None => sibling_artifact(broker_exe, name),
    }
}

/// Resolve the `holosmith` binary beside `broker_exe`, never the broker itself.
pub fn sibling_artifact(broker_exe: &std::path::Path, name: &str) -> Result<PathBuf, String> {
    let dir = broker_exe.parent().ok_or_else(|| {
        format!(
            "{} has no parent directory, so {name} cannot be found beside it",
            broker_exe.display()
        )
    })?;
    let candidate = dir.join(name);
    if candidate.is_file() {
        Ok(candidate)
    } else {
        Err(format!(
            "{} is not there beside {}: name the artifact with --helper/--product-binary or put it in the same \
             directory",
            candidate.display(),
            broker_exe.display()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    fn scratch(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "holosmith-broker-settings-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("scratch dir");
        path
    }

    #[test]
    fn staging_places_the_helper_on_the_shared_data_root_path() {
        let root = scratch("stage");
        let source = root.join("holosmith-source");
        std::fs::write(&source, b"first helper bytes").expect("source helper");
        let data = root.join("data");
        let destination = stage_session_helper(&data, &source).expect("the helper is staged");
        assert_eq!(
            destination,
            holosmith_core::container::session_helper_path(&data)
        );
        assert_eq!(
            std::fs::read(&destination).expect("staged helper"),
            b"first helper bytes"
        );
        assert_eq!(
            std::fs::metadata(&destination)
                .expect("staged metadata")
                .permissions()
                .mode()
                & 0o777,
            0o755
        );

        std::fs::write(&source, b"second helper bytes").expect("updated source helper");
        let restaged = stage_session_helper(&data, &source).expect("the helper is replaced");
        assert_eq!(restaged, destination);
        assert_eq!(
            std::fs::read(&destination).expect("replacement helper"),
            b"second helper bytes"
        );
        let leftovers: Vec<_> = std::fs::read_dir(destination.parent().expect("helper dir"))
            .expect("helper dir reads")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name())
            .filter(|name| name.to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "staging left temporary files: {leftovers:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn staging_refuses_a_missing_source_without_creating_the_destination() {
        let root = scratch("missing");
        let data = root.join("data");
        let missing = root.join("absent");
        let error = stage_session_helper(&data, &missing).expect_err("a missing source is refused");
        assert!(error.contains("absent"), "{error}");
        assert!(!holosmith_core::container::session_helper_path(&data).exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
