//! The machine settings the broker validates against and composes containers from.

use std::path::PathBuf;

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

/// One broker machine: the config, the running binary a session mounts, the logical catalogs and the fixed paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub config: Config,
    /// The session-helper artifact a session's container mounts read-only and runs as `pty`.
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
        }
    }

    /// Use `product_binary` as the binary the product images archive.
    pub fn with_product_binary(mut self, path: PathBuf) -> Self {
        self.product_binary = path;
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
