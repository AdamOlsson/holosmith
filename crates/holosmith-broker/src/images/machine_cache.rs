//! The host-owned machine build cache: local BuildKit layer scopes, their flags, mounts and eviction.
//!
//! A host build imports and exports the scope matching its subject under `<data>/cache/buildkit`: the generic base
//! image uses `base/`, and a project image or companion uses `projects/<project>/`. A Sysbox session mounts the base
//! scope and its own project scope read-only and may only import them; only BuildKit's per-session lock file is
//! writable, so the shared cache itself is never written from a session. The policy lives here behind small values:
//! [`Plan`] is the flag decision for one build (host mode from `settings`, or session mode from the explicit
//! `settings.session_build_cache` the CLI sets at the session boundary), [`session_mounts`] is the span a session
//! receives (read-only content plus its writable lock files), and [`enforce`] is the size and stale-scope cleanup
//! the broker runs under the machine build lock after a successful host build.

use std::fs::{self, OpenOptions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use holosmith_core::container::{
    BUILD_CACHE_BASE_CONTAINER_DIR, BUILD_CACHE_PROJECT_CONTAINER_DIR, Mount, SessionLaunch,
    Source, build_cache_base_dir, build_cache_project_dir, build_cache_projects_dir,
    build_cache_root, session_dir,
};

use crate::containers::ContainerSettings;

/// One GiB in bytes, matching the config key's unit.
const GIB: u64 = 1024 * 1024 * 1024;

/// BuildKit's local cache index file and the two lock files the host export and importer create.
const INDEX_FILE: &str = "index.json";
const CACHE_LOCK: &str = "cache.lock";
const INDEX_LOCK: &str = "index.json.lock";

/// The per-session directory that holds writable lock files for the read-only cache mounts.
const SESSION_LOCKS: &str = "build-cache-locks";

/// Which cache scope an image build owns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    /// The generic session base image's layers.
    Base,
    /// One project's recipe layers.
    Project(String),
}

impl Scope {
    /// The scope's directory under the data root.
    pub fn host_dir(&self, data_root: &Path) -> PathBuf {
        match self {
            Self::Base => build_cache_base_dir(data_root),
            Self::Project(project) => build_cache_project_dir(data_root, project),
        }
    }

    /// The scope's directory inside a session's mounted build cache root.
    pub fn session_dir(&self, session_root: &Path) -> PathBuf {
        match self {
            Self::Base => session_root.join("base"),
            Self::Project(_) => session_root.join("project"),
        }
    }
}

/// One host build's local-cache flag decision.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    from: Option<PathBuf>,
    to: Option<PathBuf>,
    scope_dir: Option<PathBuf>,
}

impl Plan {
    /// A build with no cache flags.
    pub fn empty() -> Self {
        Self::default()
    }

    /// The flags for one build of `scope`, from the current mode.
    ///
    /// `classic` omits the local cache entirely and is the only gate for the classic builder here. Session mode is
    /// selected only by an explicit [`ContainerSettings::session_build_cache`] root — never by the process
    /// environment — and only a valid mounted index is imported; the session never exports and never creates a
    /// directory. In host mode a non-zero `machine_build_cache_gb` creates the scope directory and exports it,
    /// importing only when a valid index is present and the build is not `no_cache`. Every filesystem failure leaves
    /// a build without cache flags rather than failing it.
    pub fn for_build(
        settings: &ContainerSettings,
        scope: Scope,
        no_cache: bool,
        classic: bool,
    ) -> Self {
        plan_for(
            settings,
            &scope,
            no_cache,
            classic,
            settings.session_build_cache.as_deref(),
        )
    }

    /// The argument vector this plan adds to a build, before the context itself.
    pub fn arguments(&self) -> Vec<String> {
        let mut arguments = Vec::new();
        if let Some(from) = &self.from {
            arguments.push("--cache-from".to_string());
            arguments.push(format!("type=local,src={}", from.display()));
        }
        if let Some(to) = &self.to {
            arguments.push("--cache-to".to_string());
            arguments.push(format!("type=local,dest={},mode=max", to.display()));
        }
        arguments
    }

    /// Refresh the scope's last-used stamp after a successful host build. Session plans carry no scope directory.
    pub fn record_use(&self) {
        if let Some(dir) = &self.scope_dir {
            touch_scope(dir);
        }
    }
}

fn plan_for(
    settings: &ContainerSettings,
    scope: &Scope,
    no_cache: bool,
    classic: bool,
    session_root: Option<&Path>,
) -> Plan {
    if classic {
        return Plan::empty();
    }
    if let Some(root) = session_root {
        return session_plan(root, scope, no_cache);
    }
    host_plan(settings, scope, no_cache)
}

fn host_plan(settings: &ContainerSettings, scope: &Scope, no_cache: bool) -> Plan {
    if settings.machine_build_cache_gb == 0 {
        return Plan::empty();
    }
    let dir = scope.host_dir(&settings.data_root);
    if !ensure_writable_scope(&dir) {
        return Plan::empty();
    }
    let from = if !no_cache && has_valid_index(&dir) {
        Some(dir.clone())
    } else {
        None
    };
    Plan {
        from,
        to: Some(dir.clone()),
        scope_dir: Some(dir),
    }
}

fn session_plan(root: &Path, scope: &Scope, no_cache: bool) -> Plan {
    if no_cache {
        return Plan::empty();
    }
    let dir = scope.session_dir(root);
    if !has_valid_index(&dir) {
        return Plan::empty();
    }
    Plan {
        from: Some(dir),
        to: None,
        scope_dir: None,
    }
}

/// Create the host scope directory and check that it is a writable directory whose lock files can be opened.
///
/// Checking the permission bits alone misses an ACL or ownership mismatch and a directory entry named like a lock
/// file; opening both files proves the host build can actually create BuildKit's locks before cache flags are added.
fn ensure_writable_scope(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err()
        || !fs::metadata(dir).is_ok_and(|metadata| metadata.is_dir())
    {
        return false;
    }
    [CACHE_LOCK, INDEX_LOCK].iter().all(|name| {
        OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join(name))
            .is_ok()
    })
}

/// Whether `dir` holds BuildKit's local cache index: an OCI image index with `schemaVersion: 2` and a `manifests`
/// array, optionally carrying the OCI image index media type.
fn has_valid_index(dir: &Path) -> bool {
    let path = dir.join(INDEX_FILE);
    let Ok(bytes) = fs::read(&path) else {
        return false;
    };
    index_is_valid(&bytes)
}

fn index_is_valid(bytes: &[u8]) -> bool {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return false;
    };
    let Some(object) = value.as_object() else {
        return false;
    };
    let schema_ok = object
        .get("schemaVersion")
        .and_then(serde_json::Value::as_u64)
        == Some(2);
    let manifests_ok = object
        .get("manifests")
        .is_some_and(serde_json::Value::is_array);
    let media_ok = match object.get("mediaType") {
        Some(media) => media.as_str() == Some("application/vnd.oci.image.index.v1+json"),
        None => true,
    };
    schema_ok && manifests_ok && media_ok
}

/// Whether a failed BuildKit build log or sentence names the local cache layer rather than the recipe.
///
/// Only an error or failure line is classified: BuildKit emits a non-fatal `WARNING:` when it skips an unusable local
/// cache import and continues, so a recipe that fails after such a warning is the recipe's failure and is not retried.
pub(crate) fn failure_is_cache(text: &str) -> bool {
    text.lines()
        .filter(|line| !line.contains("WARNING:"))
        .any(|line| {
            line.contains("failed to lock cache store")
                || line.contains("error writing layer blob:")
                || (line.contains("local cache import") && line.contains("skipped due to err"))
                || (line.contains("could not lock")
                    && (line.contains(INDEX_LOCK) || line.contains(CACHE_LOCK)))
        })
}

/// The cache mounts a session receives, or nothing when the cache is off or the launch is not Sysbox.
///
/// Only the base scope and the session's own project scope are mounted, and only when each exists as a real directory.
/// Each scope is mounted read-only, with one per-session writable file bound over `index.json.lock` because
/// BuildKit's local cache importer locks its source directory; the shared cache content stays read-only and the lock
/// lives under the session's own storage. Mounting the project scope refreshes its last-used stamp.
pub fn session_mounts(
    data_root: &Path,
    session_id: &str,
    project: &str,
    enabled: bool,
    launch: SessionLaunch,
) -> Vec<Mount> {
    if !enabled || launch != SessionLaunch::Sysbox {
        return Vec::new();
    }
    let mut mounts = Vec::new();
    let base = build_cache_base_dir(data_root);
    if is_real_dir(&base) {
        mounts.push(Mount {
            host: base.clone(),
            at: PathBuf::from(BUILD_CACHE_BASE_CONTAINER_DIR),
            read_only: true,
            source: Source::Directory,
        });
        if let Some(lock) = session_lock_mount(
            data_root,
            session_id,
            "base",
            &base,
            Path::new(BUILD_CACHE_BASE_CONTAINER_DIR),
        ) {
            mounts.push(lock);
        }
    }
    let project_dir = build_cache_project_dir(data_root, project);
    if is_real_dir(&project_dir) {
        touch_scope(&project_dir);
        mounts.push(Mount {
            host: project_dir.clone(),
            at: PathBuf::from(BUILD_CACHE_PROJECT_CONTAINER_DIR),
            read_only: true,
            source: Source::Directory,
        });
        if let Some(lock) = session_lock_mount(
            data_root,
            session_id,
            "project",
            &project_dir,
            Path::new(BUILD_CACHE_PROJECT_CONTAINER_DIR),
        ) {
            mounts.push(lock);
        }
    }
    mounts
}

/// A per-session writable `index.json.lock` mounted over a read-only scope's lock path.
///
/// Docker needs the file target to exist inside the read-only directory mount before it can overlay the writable
/// lock, so a zero-byte placeholder is created in the host scope when absent. Any failure falls back to the
/// read-only content mount alone: BuildKit then skips the import with a warning and the build still runs.
fn session_lock_mount(
    data_root: &Path,
    session_id: &str,
    label: &str,
    host_scope: &Path,
    container_scope: &Path,
) -> Option<Mount> {
    let target = host_scope.join(INDEX_LOCK);
    if !target.is_file() && fs::write(&target, []).is_err() {
        return None;
    }
    let locks = session_dir(data_root, session_id).join(SESSION_LOCKS);
    fs::create_dir_all(&locks).ok()?;
    let lock_host = locks.join(format!("{label}.lock"));
    fs::write(&lock_host, []).ok()?;
    let _ = fs::set_permissions(&lock_host, fs::Permissions::from_mode(0o644));
    Some(Mount {
        host: lock_host,
        at: container_scope.join(INDEX_LOCK),
        read_only: false,
        source: Source::File,
    })
}

/// Whether `path` itself is a directory, without following a symlink.
fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_dir())
}

/// Refresh a scope directory's last-used stamp through its own mtime, silently on any failure.
fn touch_scope(dir: &Path) {
    if let Ok(file) = fs::File::open(dir) {
        let _ = file.set_modified(SystemTime::now());
    }
}

fn last_used(dir: &Path) -> SystemTime {
    fs::metadata(dir)
        .and_then(|metadata| metadata.modified())
        .unwrap_or(UNIX_EPOCH)
}

/// Enforce the configured cap and remove project scopes whose project is gone.
///
/// Called by host build paths while the machine build lock is held; every filesystem failure is best-effort and
/// never fails a build. `machine_build_cache_gb == 0` and an absent cache root both return without creating anything.
pub fn enforce(settings: &ContainerSettings) {
    if settings.session_build_cache.is_some() {
        return;
    }
    let cap_bytes = settings.machine_build_cache_gb.saturating_mul(GIB);
    enforce_at(&settings.data_root, &settings.projects_root, cap_bytes);
}

fn enforce_at(data_root: &Path, projects_root: &Path, cap_bytes: u64) {
    if cap_bytes == 0 {
        return;
    }
    let root = build_cache_root(data_root);
    if !is_real_dir(&root) {
        return;
    }
    let projects_cache = build_cache_projects_dir(data_root);
    remove_stale_projects(&projects_cache, projects_root);
    let base = build_cache_base_dir(data_root);
    let base_size = if is_real_dir(&base) {
        tree_size(&base)
    } else {
        0
    };
    let mut projects = project_scopes(&projects_cache);
    let mut total: u128 = u128::from(base_size)
        + projects
            .iter()
            .map(|scope| u128::from(scope.size))
            .sum::<u128>();
    let cap = u128::from(cap_bytes);
    projects.sort_by(|left, right| {
        left.modified
            .cmp(&right.modified)
            .then_with(|| left.name.cmp(&right.name))
    });
    for scope in &projects {
        if total <= cap {
            break;
        }
        if fs::remove_dir_all(&scope.path).is_ok() {
            total = total.saturating_sub(u128::from(scope.size));
        }
    }
    if u128::from(base_size) > cap && is_real_dir(&base) {
        let _ = fs::remove_dir_all(&base);
    }
}

fn remove_stale_projects(projects_cache: &Path, projects_root: &Path) {
    // A missing or unreadable projects root is not evidence that every project is gone: treating it as an empty
    // root would evict every project scope on a misconfigured or temporarily unmounted machine.
    if !fs::metadata(projects_root).is_ok_and(|metadata| metadata.is_dir())
        || fs::read_dir(projects_root).is_err()
    {
        return;
    }
    let Ok(entries) = fs::read_dir(projects_cache) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !projects_root.join(name).is_dir() {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

struct ProjectScope {
    name: String,
    path: PathBuf,
    size: u64,
    modified: SystemTime,
}

fn project_scopes(projects_cache: &Path) -> Vec<ProjectScope> {
    let Ok(entries) = fs::read_dir(projects_cache) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            if !entry.file_type().ok()?.is_dir() {
                return None;
            }
            let name = entry.file_name().into_string().ok()?;
            let path = entry.path();
            Some(ProjectScope {
                size: tree_size(&path),
                modified: last_used(&path),
                name,
                path,
            })
        })
        .collect()
}

/// Total bytes of regular files under `path`, without following symlinks.
fn tree_size(path: &Path) -> u64 {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return 0;
    };
    if metadata.file_type().is_symlink() {
        return 0;
    }
    if metadata.is_file() {
        return metadata.len();
    }
    if !metadata.is_dir() {
        return 0;
    }
    let mut total = 0u64;
    let Ok(entries) = fs::read_dir(path) else {
        return total;
    };
    for entry in entries.flatten() {
        total = total.saturating_add(tree_size(&entry.path()));
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// A realistic BuildKit local cache index: an OCI image index with schemaVersion 2 and a manifests array.
    const VALID_INDEX: &str = r#"{"schemaVersion":2,"mediaType":"application/vnd.oci.image.index.v1+json","manifests":[{"mediaType":"application/vnd.oci.image.manifest.v1+json","digest":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","size":123}]}"#;

    const SESSION_ID: &str = "0123456789abcdef";

    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn scratch(label: &str) -> Scratch {
        let path = std::env::temp_dir().join(format!(
            "holosmith-machine-cache-{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or_default()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("scratch directory");
        Scratch(path)
    }

    fn settings(data: &Path, projects: &Path, cap_gb: u64) -> ContainerSettings {
        let mut settings = ContainerSettings::at(projects, data);
        settings.machine_build_cache_gb = cap_gb;
        settings
    }

    fn seed_scope(dir: &Path, index: &str) {
        fs::create_dir_all(dir).expect("scope directory");
        fs::write(dir.join("index.json"), index).expect("scope index");
    }

    fn seed_bytes(dir: &Path, bytes: usize) {
        fs::create_dir_all(dir).expect("scope directory");
        fs::write(dir.join("blob"), vec![0u8; bytes]).expect("scope blob");
    }

    fn set_modified(path: &Path, at: SystemTime) {
        let file = fs::File::open(path).expect("path opens");
        file.set_modified(at).expect("mtime is settable");
    }

    fn plan_args(
        settings: &ContainerSettings,
        scope: Scope,
        no_cache: bool,
        classic: bool,
        session_root: Option<&Path>,
    ) -> Vec<String> {
        plan_for(settings, &scope, no_cache, classic, session_root).arguments()
    }

    #[test]
    fn a_disabled_cache_adds_no_arguments_or_directories() {
        let scratch = scratch("disabled");
        let data = scratch.0.join("data");
        let projects = scratch.0.join("projects");
        fs::create_dir_all(&data).expect("data root");
        fs::create_dir_all(&projects).expect("projects root");
        let settings = settings(&data, &projects, 0);
        for scope in [Scope::Base, Scope::Project("demo".to_string())] {
            let plan = plan_for(&settings, &scope, false, false, None);
            assert!(plan.arguments().is_empty());
            plan.record_use();
        }
        assert!(!build_cache_root(&data).exists());
    }

    #[test]
    fn host_build_arguments_import_and_export_the_scoped_cache() {
        let scratch = scratch("host");
        let data = scratch.0.join("data");
        let projects = scratch.0.join("projects");
        fs::create_dir_all(&data).expect("data root");
        fs::create_dir_all(&projects).expect("projects root");
        let settings = settings(&data, &projects, 10);
        let base = build_cache_base_dir(&data);
        let demo = build_cache_project_dir(&data, "demo");
        seed_scope(&base, VALID_INDEX);
        seed_scope(&demo, VALID_INDEX);
        assert_eq!(
            plan_args(&settings, Scope::Base, false, false, None),
            [
                "--cache-from".to_string(),
                format!("type=local,src={}", base.display()),
                "--cache-to".to_string(),
                format!("type=local,dest={},mode=max", base.display()),
            ]
        );
        assert_eq!(
            plan_args(
                &settings,
                Scope::Project("demo".to_string()),
                false,
                false,
                None
            ),
            [
                "--cache-from".to_string(),
                format!("type=local,src={}", demo.display()),
                "--cache-to".to_string(),
                format!("type=local,dest={},mode=max", demo.display()),
            ]
        );
        let other = build_cache_project_dir(&data, "other");
        assert_eq!(
            plan_args(
                &settings,
                Scope::Project("other".to_string()),
                false,
                false,
                None
            ),
            [
                "--cache-to".to_string(),
                format!("type=local,dest={},mode=max", other.display()),
            ]
        );
        assert!(
            other.is_dir(),
            "the exports scope directory was not created"
        );
    }

    #[test]
    fn a_missing_or_corrupt_index_omits_the_import_and_keeps_the_export() {
        let scratch = scratch("index");
        let data = scratch.0.join("data");
        let projects = scratch.0.join("projects");
        fs::create_dir_all(&data).expect("data root");
        fs::create_dir_all(&projects).expect("projects root");
        let settings = settings(&data, &projects, 10);
        let demo = build_cache_project_dir(&data, "demo");
        let scope = Scope::Project("demo".to_string());
        let export = format!("type=local,dest={},mode=max", demo.display());
        let import = format!("type=local,src={}", demo.display());
        let missing = plan_args(&settings, scope.clone(), false, false, None);
        assert!(!missing.iter().any(|arg| arg == &import));
        assert!(missing.contains(&export), "{missing:?}");
        fs::write(demo.join("index.json"), "not json").expect("corrupt index");
        let corrupt = plan_args(&settings, scope.clone(), false, false, None);
        assert!(!corrupt.iter().any(|arg| arg == &import));
        assert!(corrupt.contains(&export), "{corrupt:?}");
        fs::write(demo.join("index.json"), VALID_INDEX).expect("valid index");
        let valid = plan_args(&settings, scope, false, false, None);
        assert!(valid.contains(&import), "{valid:?}");
        assert!(valid.contains(&export), "{valid:?}");
    }

    #[test]
    fn session_builds_import_an_existing_index_and_never_export() {
        let scratch = scratch("session");
        let data = scratch.0.join("data");
        let projects = scratch.0.join("projects");
        fs::create_dir_all(&data).expect("data root");
        fs::create_dir_all(&projects).expect("projects root");
        let settings = settings(&data, &projects, 10);
        let root = scratch.0.join("mounted-cache");
        fs::create_dir_all(&root).expect("session cache root");
        let base = root.join("base");
        let project = root.join("project");
        seed_scope(&base, VALID_INDEX);
        seed_scope(&project, VALID_INDEX);
        assert_eq!(
            plan_args(&settings, Scope::Base, false, false, Some(&root)),
            [
                "--cache-from".to_string(),
                format!("type=local,src={}", base.display()),
            ]
        );
        assert_eq!(
            plan_args(
                &settings,
                Scope::Project("demo".to_string()),
                false,
                false,
                Some(&root)
            ),
            [
                "--cache-from".to_string(),
                format!("type=local,src={}", project.display()),
            ]
        );
        assert!(
            !plan_args(&settings, Scope::Base, false, false, Some(&root))
                .iter()
                .any(|arg| arg == "--cache-to")
        );
        assert!(!build_cache_root(&data).exists());
        let absent = scratch.0.join("absent-root");
        fs::create_dir_all(&absent).expect("absent session root");
        assert!(
            plan_args(&settings, Scope::Base, false, false, Some(&absent)).is_empty(),
            "a session without a valid index received cache flags"
        );
        assert!(!absent.join("base").exists());
        assert!(
            plan_args(&settings, Scope::Base, true, false, Some(&root)).is_empty(),
            "a forced session build imported a cache"
        );
    }

    #[test]
    fn classic_builder_omits_the_local_cache_flags() {
        let scratch = scratch("classic");
        let data = scratch.0.join("data");
        let projects = scratch.0.join("projects");
        fs::create_dir_all(&data).expect("data root");
        fs::create_dir_all(&projects).expect("projects root");
        let host_settings = settings(&data, &projects, 10);
        let base = build_cache_base_dir(&data);
        seed_scope(&base, VALID_INDEX);
        let scope = Scope::Base;
        assert!(plan_args(&host_settings, scope.clone(), false, true, None).is_empty());
        assert!(
            plan_for(&host_settings, &scope, false, true, None)
                .scope_dir
                .is_none()
        );
        assert!(!plan_args(&host_settings, scope, false, false, None).is_empty());
        let bare = scratch.0.join("classic-bare");
        fs::create_dir_all(&bare).expect("bare data root");
        let bare_settings = settings(&bare, &projects, 10);
        assert!(plan_args(&bare_settings, Scope::Base, false, true, None).is_empty());
        assert!(!build_cache_base_dir(&bare).exists());
    }

    #[test]
    fn a_forced_build_ignores_the_import_and_still_exports() {
        let scratch = scratch("forced");
        let data = scratch.0.join("data");
        let projects = scratch.0.join("projects");
        fs::create_dir_all(&data).expect("data root");
        fs::create_dir_all(&projects).expect("projects root");
        let settings = settings(&data, &projects, 10);
        let demo = build_cache_project_dir(&data, "demo");
        seed_scope(&demo, VALID_INDEX);
        let host = plan_args(
            &settings,
            Scope::Project("demo".to_string()),
            true,
            false,
            None,
        );
        assert!(!host.iter().any(|arg| arg == "--cache-from"), "{host:?}");
        assert!(
            host.windows(2).any(|pair| pair[0] == "--cache-to"
                && pair[1] == format!("type=local,dest={},mode=max", demo.display())),
            "{host:?}"
        );
        let root = scratch.0.join("mounted");
        seed_scope(&root.join("project"), VALID_INDEX);
        assert!(
            plan_args(
                &settings,
                Scope::Project("demo".to_string()),
                true,
                false,
                Some(&root)
            )
            .is_empty()
        );
    }

    #[test]
    fn cache_flags_mark_host_and_session_scope_paths() {
        let scratch = scratch("paths");
        let data = scratch.0.join("data");
        let projects = scratch.0.join("projects");
        fs::create_dir_all(&data).expect("data root");
        fs::create_dir_all(&projects).expect("projects root");
        let settings = settings(&data, &projects, 10);
        let host = build_cache_project_dir(&data, "demo");
        seed_scope(&host, VALID_INDEX);
        let host_args = plan_args(
            &settings,
            Scope::Project("demo".to_string()),
            false,
            false,
            None,
        );
        assert!(
            host_args
                .iter()
                .any(|arg| arg.contains(&host.display().to_string()))
        );
        let root = scratch.0.join("mounted");
        let session = root.join("project");
        seed_scope(&session, VALID_INDEX);
        let session_args = plan_args(
            &settings,
            Scope::Project("demo".to_string()),
            false,
            false,
            Some(&root),
        );
        assert!(
            session_args
                .iter()
                .any(|arg| arg == &format!("type=local,src={}", session.display()))
        );
        assert!(
            !session_args
                .iter()
                .any(|arg| arg.contains(&host.display().to_string()))
        );
    }

    #[test]
    fn touching_a_scope_makes_it_the_most_recently_used() {
        let scratch = scratch("touch");
        let data = scratch.0.join("data");
        let projects = scratch.0.join("projects");
        fs::create_dir_all(&data).expect("data root");
        fs::create_dir_all(&projects).expect("projects root");
        let settings = settings(&data, &projects, 10);
        let demo = build_cache_project_dir(&data, "demo");
        seed_scope(&demo, VALID_INDEX);
        let old = SystemTime::now() - Duration::from_secs(600);
        set_modified(&demo, old);
        let plan = plan_for(
            &settings,
            &Scope::Project("demo".to_string()),
            false,
            false,
            None,
        );
        plan.record_use();
        assert!(last_used(&demo) > old);
        let session_old = SystemTime::now() - Duration::from_secs(600);
        set_modified(&demo, session_old);
        let session = plan_for(
            &settings,
            &Scope::Project("demo".to_string()),
            false,
            false,
            Some(&scratch.0.join("mounted")),
        );
        session.record_use();
        assert_eq!(
            last_used(&demo),
            session_old,
            "a session plan changed the host scope's stamp"
        );
    }

    #[test]
    fn session_mounts_expose_only_base_and_the_own_project_read_only() {
        let scratch = scratch("mounts");
        let data = scratch.0.join("data");
        let projects = scratch.0.join("projects");
        fs::create_dir_all(&data).expect("data root");
        fs::create_dir_all(&projects).expect("projects root");
        let base = build_cache_base_dir(&data);
        let demo = build_cache_project_dir(&data, "demo");
        let other = build_cache_project_dir(&data, "other");
        fs::create_dir_all(&base).expect("base scope");
        fs::create_dir_all(&demo).expect("demo scope");
        fs::create_dir_all(&other).expect("other scope");
        let old = SystemTime::now() - Duration::from_secs(600);
        set_modified(&demo, old);
        let mounts = session_mounts(&data, SESSION_ID, "demo", true, SessionLaunch::Sysbox);
        assert_eq!(mounts.len(), 4);
        assert_eq!(
            mounts[0].argument(),
            format!("{}:{}:ro", base.display(), BUILD_CACHE_BASE_CONTAINER_DIR)
        );
        assert_eq!(
            mounts[1].argument(),
            format!(
                "{}:{}/index.json.lock",
                data.join("sessions")
                    .join(SESSION_ID)
                    .join("build-cache-locks/base.lock")
                    .display(),
                BUILD_CACHE_BASE_CONTAINER_DIR
            )
        );
        assert_eq!(
            mounts[2].argument(),
            format!(
                "{}:{}:ro",
                demo.display(),
                BUILD_CACHE_PROJECT_CONTAINER_DIR
            )
        );
        assert_eq!(
            mounts[3].argument(),
            format!(
                "{}:{}/index.json.lock",
                data.join("sessions")
                    .join(SESSION_ID)
                    .join("build-cache-locks/project.lock")
                    .display(),
                BUILD_CACHE_PROJECT_CONTAINER_DIR
            )
        );
        assert!(mounts[0].read_only && mounts[2].read_only);
        assert!(!mounts[1].read_only && !mounts[3].read_only);
        assert!(mounts.iter().all(|mount| !mount.host.starts_with(&other)));
        assert!(
            base.join("index.json.lock").is_file() && demo.join("index.json.lock").is_file(),
            "a mount target was not created in the host scope"
        );
        assert!(last_used(&demo) > old, "mounting did not refresh the stamp");
        assert!(session_mounts(&data, SESSION_ID, "demo", false, SessionLaunch::Sysbox).is_empty());
        assert!(
            session_mounts(&data, SESSION_ID, "demo", true, SessionLaunch::Standard).is_empty()
        );
        let absent = scratch.0.join("absent-data");
        fs::create_dir_all(&absent).expect("absent data root");
        assert!(
            session_mounts(&absent, SESSION_ID, "demo", true, SessionLaunch::Sysbox).is_empty()
        );
    }

    #[test]
    fn an_index_must_be_an_oci_image_index() {
        assert!(index_is_valid(VALID_INDEX.as_bytes()));
        assert!(index_is_valid(br#"{"schemaVersion":2,"manifests":[]}"#));
        for bad in [
            "{}",
            "[]",
            "not json",
            r#"{"schemaVersion":1,"manifests":[]}"#,
            r#"{"schemaVersion":2}"#,
            r#"{"schemaVersion":2,"manifests":{}}"#,
            r#"{"schemaVersion":2,"mediaType":"text/plain","manifests":[]}"#,
        ] {
            assert!(
                !index_is_valid(bad.as_bytes()),
                "accepted malformed index: {bad}"
            );
        }
    }

    #[test]
    fn the_explicit_session_cache_root_is_the_only_session_mode_selector() {
        let scratch = scratch("explicit");
        let data = scratch.0.join("data");
        let projects = scratch.0.join("projects");
        fs::create_dir_all(&data).expect("data root");
        fs::create_dir_all(&projects).expect("projects root");
        let mut explicit = settings(&data, &projects, 10);
        let session_root = scratch.0.join("mounted");
        seed_scope(&session_root.join("project"), VALID_INDEX);
        explicit.session_build_cache = Some(session_root.clone());
        let session = Plan::for_build(&explicit, Scope::Project("demo".to_string()), false, false);
        assert_eq!(
            session.arguments(),
            [
                "--cache-from".to_string(),
                format!("type=local,src={}", session_root.join("project").display()),
            ]
        );
        let host = settings(&data, &projects, 10);
        let host_plan = Plan::for_build(&host, Scope::Project("demo".to_string()), false, false);
        assert_eq!(
            host_plan.arguments(),
            [
                "--cache-to".to_string(),
                format!(
                    "type=local,dest={},mode=max",
                    build_cache_project_dir(&data, "demo").display()
                ),
            ]
        );
    }

    #[test]
    fn cache_failure_classifier_only_matches_cache_layer_failures() {
        for cache_text in [
            "ERROR: failed to build: failed to solve: error writing layer blob: rpc error: code = Unknown desc = failed to lock cache store for export: open /cache/cache.lock: permission denied",
            "ERROR: failed to build: failed to solve: could not lock /cache/index.json.lock: open /cache/index.json.lock: permission denied",
            "ERROR: failed to build: failed to solve: local cache import at /cache skipped due to err: could not lock /cache/index.json.lock: open /cache/index.json.lock: permission denied",
        ] {
            assert!(failure_is_cache(cache_text), "{cache_text}");
        }
        for recipe_text in [
            "ERROR: process \"/bin/sh -c exit 1\": exit code: 1",
            "RUN the failing step printed this line",
            "#5 ERROR: process \"/bin/sh -c echo cache export\": exit code: 1",
            "WARNING: local cache import at /cache skipped due to err: could not lock /cache/index.json.lock: open /cache/index.json.lock: permission denied",
            "WARNING: local cache import at /cache skipped due to err: could not lock /cache/index.json.lock: open /cache/index.json.lock: permission denied\nERROR: process \"/bin/sh -c exit 1\": exit code: 1",
        ] {
            assert!(!failure_is_cache(recipe_text), "{recipe_text}");
        }
    }

    #[test]
    fn eviction_removes_stale_project_scopes_and_evicts_oldest_projects_first() {
        let scratch = scratch("evict");
        let data = scratch.0.join("data");
        let projects = scratch.0.join("projects");
        fs::create_dir_all(&data).expect("data root");
        let base = build_cache_base_dir(&data);
        seed_bytes(&base, 10);
        let cache_projects = build_cache_projects_dir(&data);
        let gone = cache_projects.join("gone");
        seed_bytes(&gone, 50);
        for (name, bytes, age) in [("a", 100, 300), ("b", 200, 200), ("c", 300, 100)] {
            fs::create_dir_all(projects.join(name)).expect("project directory");
            seed_bytes(&cache_projects.join(name), bytes);
            set_modified(
                &cache_projects.join(name),
                SystemTime::now() - Duration::from_secs(age),
            );
        }
        enforce_at(&data, &projects, 310);
        assert!(!gone.exists(), "a stale project scope survived");
        assert!(!cache_projects.join("a").exists());
        assert!(!cache_projects.join("b").exists());
        assert!(cache_projects.join("c").is_dir());
        assert!(base.is_dir());
    }

    #[test]
    fn equal_last_used_project_scopes_evict_by_name() {
        let scratch = scratch("evict-tie");
        let data = scratch.0.join("data");
        let projects = scratch.0.join("projects");
        fs::create_dir_all(&data).expect("data root");
        let cache_projects = build_cache_projects_dir(&data);
        let same = SystemTime::now() - Duration::from_secs(100);
        for name in ["alpha", "beta"] {
            fs::create_dir_all(projects.join(name)).expect("project directory");
            seed_bytes(&cache_projects.join(name), 100);
            set_modified(&cache_projects.join(name), same);
        }
        enforce_at(&data, &projects, 150);
        assert!(!cache_projects.join("alpha").exists());
        assert!(cache_projects.join("beta").is_dir());
    }

    #[test]
    fn a_project_missing_from_the_projects_root_loses_its_scope() {
        let scratch = scratch("stale");
        let data = scratch.0.join("data");
        let projects = scratch.0.join("projects");
        fs::create_dir_all(&data).expect("data root");
        fs::create_dir_all(&projects).expect("projects root");
        let cache_projects = build_cache_projects_dir(&data);
        seed_bytes(&cache_projects.join("kept"), 10);
        seed_bytes(&cache_projects.join("removed"), 10);
        fs::create_dir_all(projects.join("kept")).expect("kept project");
        enforce_at(&data, &projects, 10 * GIB);
        assert!(cache_projects.join("kept").is_dir());
        assert!(!cache_projects.join("removed").exists());
    }

    #[test]
    fn stale_project_cleanup_is_skipped_when_the_projects_root_is_missing_or_unreadable() {
        let scratch = scratch("stale-root");
        let data = scratch.0.join("data");
        fs::create_dir_all(&data).expect("data root");
        let cache_projects = build_cache_projects_dir(&data);
        seed_bytes(&cache_projects.join("kept"), 10);
        let missing = scratch.0.join("missing-projects");
        enforce_at(&data, &missing, 10 * GIB);
        assert!(
            cache_projects.join("kept").is_dir(),
            "a missing projects root evicted the scope"
        );
        let file = scratch.0.join("projects-file");
        fs::write(&file, "not a directory").expect("projects file");
        enforce_at(&data, &file, 10 * GIB);
        assert!(
            cache_projects.join("kept").is_dir(),
            "a non-directory projects root evicted the scope"
        );
        let unreadable = scratch.0.join("unreadable-projects");
        fs::create_dir_all(&unreadable).expect("unreadable projects root");
        let mut permissions = fs::metadata(&unreadable).expect("metadata").permissions();
        permissions.set_mode(0o000);
        fs::set_permissions(&unreadable, permissions).expect("chmod projects root");
        if fs::read_dir(&unreadable).is_err() {
            enforce_at(&data, &unreadable, 10 * GIB);
            assert!(
                cache_projects.join("kept").is_dir(),
                "an unreadable projects root evicted the scope"
            );
        }
        let mut permissions = fs::metadata(&unreadable).expect("metadata").permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&unreadable, permissions).expect("restore projects root");
    }

    #[test]
    fn eviction_keeps_the_base_scope_until_it_alone_exceeds_the_cap() {
        let scratch = scratch("base-cap");
        let data = scratch.0.join("data");
        let projects = scratch.0.join("projects");
        fs::create_dir_all(&data).expect("data root");
        let base = build_cache_base_dir(&data);
        let cache_projects = build_cache_projects_dir(&data);
        fs::create_dir_all(&projects).expect("projects root");
        seed_bytes(&base, 300);
        fs::create_dir_all(projects.join("a")).expect("project a");
        seed_bytes(&cache_projects.join("a"), 500);
        enforce_at(&data, &projects, 400);
        assert!(!cache_projects.join("a").exists());
        assert!(
            base.is_dir(),
            "the base scope went before the cap required it"
        );

        seed_bytes(&base, 400);
        fs::write(base.join("blob"), vec![0u8; 500]).expect("larger base blob");
        fs::create_dir_all(projects.join("a")).expect("project a");
        seed_bytes(&cache_projects.join("a"), 10);
        enforce_at(&data, &projects, 400);
        assert!(!cache_projects.join("a").exists());
        assert!(!base.exists(), "a base scope over the cap survived");
    }

    #[test]
    fn an_unwritable_cache_directory_omits_flags_without_failing_the_plan() {
        let scratch = scratch("unwritable");
        let data = scratch.0.join("data");
        let projects = scratch.0.join("projects");
        fs::create_dir_all(&data).expect("data root");
        fs::create_dir_all(&projects).expect("projects root");
        let settings = settings(&data, &projects, 10);
        let demo = build_cache_project_dir(&data, "demo");
        fs::create_dir_all(&demo).expect("scope dir");
        let mut permissions = fs::metadata(&demo).expect("scope metadata").permissions();
        use std::os::unix::fs::PermissionsExt as _;
        permissions.set_mode(0o555);
        fs::set_permissions(&demo, permissions).expect("read-only scope");
        assert!(
            plan_args(
                &settings,
                Scope::Project("demo".to_string()),
                false,
                false,
                None
            )
            .is_empty()
        );
        let mut permissions = fs::metadata(&demo).expect("scope metadata").permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&demo, permissions).expect("restore scope");
        let blocked = build_cache_project_dir(&data, "blocked");
        fs::create_dir_all(blocked.parent().expect("parent")).expect("parent dir");
        fs::write(&blocked, "not a directory").expect("blocking file");
        assert!(
            plan_args(
                &settings,
                Scope::Project("blocked".to_string()),
                false,
                false,
                None
            )
            .is_empty()
        );
        let locked = build_cache_project_dir(&data, "locked");
        fs::create_dir_all(locked.join("cache.lock")).expect("blocked lock directory");
        assert!(
            plan_args(
                &settings,
                Scope::Project("locked".to_string()),
                false,
                false,
                None
            )
            .is_empty(),
            "a scope whose lock path cannot be opened still received cache flags"
        );
    }
}
