//! Shared container contracts: mounts, names and the session shape.
//!
//! Docker argument composition belongs to the broker role; this module owns the values both a session's container
//! and one image run read.

mod mounts;
mod resources;
mod shape;

pub use mounts::*;
pub use resources::*;
pub use shape::*;

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn the_shared_shape_spells_the_session_flags_once() {
        let shape = SessionShape {
            limits: Limits {
                cpus: 3,
                memory_mb: 1024,
                pids: 64,
            },
            user: Some((1000, 1000)),
        };
        assert_eq!(shape.lifecycle(), vec!["-i", "--rm", "--init"]);
        assert_eq!(
            shape.hardening(),
            vec![
                "--cap-drop",
                "ALL",
                "--security-opt",
                "no-new-privileges",
                "--workdir",
                WORKDIR,
            ]
        );
        assert_eq!(
            shape.limit_flags(),
            vec!["--cpus", "3", "--memory", "1024m", "--pids-limit", "64"]
        );
        assert_eq!(shape.identity(), vec!["--user", "1000:1000"]);
        assert_eq!(
            shape.arguments(),
            vec![
                "-i",
                "--rm",
                "--init",
                "--cap-drop",
                "ALL",
                "--security-opt",
                "no-new-privileges",
                "--workdir",
                "/work",
                "--cpus",
                "3",
                "--memory",
                "1024m",
                "--pids-limit",
                "64",
                "--user",
                "1000:1000",
            ]
        );
    }

    #[test]
    fn a_mount_contract_is_a_host_path_a_container_path_and_its_kind() {
        let mount = Mount {
            host: PathBuf::from("/srv/project/.git/config"),
            at: PathBuf::from("/srv/project/.git/config"),
            read_only: true,
            source: Source::File,
        };
        assert_eq!(
            mount.argument(),
            "/srv/project/.git/config:/srv/project/.git/config:ro"
        );
        let directory = Mount {
            host: PathBuf::from("/tmp"),
            at: PathBuf::from("/tmp"),
            read_only: false,
            source: Source::Directory,
        };
        assert_eq!(directory.argument(), "/tmp:/tmp");
    }

    #[test]
    fn the_six_mounts_name_the_worktree_the_git_tree_the_agent_home_and_the_helper() {
        let worktree = Path::new("/projects/.worktrees/abc");
        let repository = Path::new("/projects/demo");
        let home = PathBuf::from("/data/sessions/abc/pi-home");
        let helper = Path::new("/usr/local/bin/holosmith");
        let paths = WorktreePaths::new(worktree, repository);
        let mounts = Mounts::of(&paths, home.clone(), helper);
        let rendered: Vec<String> = mounts.all().iter().map(|mount| mount.argument()).collect();
        assert_eq!(
            rendered,
            [
                "/projects/.worktrees/abc:/work".to_string(),
                "/projects/demo/.git:/projects/demo/.git".to_string(),
                "/projects/demo/.git/hooks:/projects/demo/.git/hooks:ro".to_string(),
                "/projects/demo/.git/config:/projects/demo/.git/config:ro".to_string(),
                format!("{}:{}", home.display(), home.display()),
                "/usr/local/bin/holosmith:/usr/local/bin/holosmith:ro".to_string(),
            ]
        );
        assert_eq!(mounts.config.source, Source::File);
        assert_eq!(mounts.helper.source, Source::File);
        assert!(!mounts.worktree.read_only);
        assert!(!mounts.git_dir.read_only);
        assert!(mounts.hooks.read_only);
    }

    #[test]
    fn the_session_helper_lives_under_the_shared_data_root() {
        assert_eq!(
            session_helper_path(Path::new("/var/lib/holosmith/data")),
            PathBuf::from("/var/lib/holosmith/data/bin/holosmith")
        );
    }

    #[test]
    fn build_cache_paths_split_base_from_one_project_scope() {
        let root = Path::new("/var/lib/holosmith/data");
        assert_eq!(
            build_cache_root(root),
            PathBuf::from("/var/lib/holosmith/data/cache/buildkit")
        );
        assert_eq!(
            build_cache_base_dir(root),
            PathBuf::from("/var/lib/holosmith/data/cache/buildkit/base")
        );
        assert_eq!(
            build_cache_projects_dir(root),
            PathBuf::from("/var/lib/holosmith/data/cache/buildkit/projects")
        );
        assert_eq!(
            build_cache_project_dir(root, "demo"),
            PathBuf::from("/var/lib/holosmith/data/cache/buildkit/projects/demo")
        );
        assert_ne!(
            build_cache_project_dir(root, "one"),
            build_cache_project_dir(root, "two")
        );
        assert_eq!(BUILD_CACHE_ENV, "HOLOSMITH_BUILD_CACHE");
        assert_eq!(BUILD_CACHE_CONTAINER_ROOT, "/var/cache/holosmith/buildkit");
        assert_eq!(
            BUILD_CACHE_BASE_CONTAINER_DIR,
            "/var/cache/holosmith/buildkit/base"
        );
        assert_eq!(
            BUILD_CACHE_PROJECT_CONTAINER_DIR,
            "/var/cache/holosmith/buildkit/project"
        );
    }

    #[test]
    fn names_are_fixed_across_every_session_and_proxy_address() {
        assert_eq!(container_name("abc"), "s_abc");
        assert_eq!(network_name("abc"), "agents_abc");
        assert_eq!(companion_session_prefix("abc"), "c_abc_");
        assert_eq!(companion_name("abc", "side"), "c_abc_side");
        assert_eq!(PROXY_NAME, "egress-proxy");
        assert_eq!(PROXY_ALIAS, PROXY_NAME);
        assert_eq!(PINNED_PROXY_NAME, "pinned-proxy");
        assert_eq!(PINNED_PROXY_ALIAS, PINNED_PROXY_NAME);
        assert_eq!(proxy_url("abc"), "http://abc@egress-proxy:3128");
    }

    fn ownership_scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "holosmith-ownership-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the scratch directory is creatable");
        path
    }

    #[test]
    fn ownership_mismatches_walks_physically_sorts_and_never_follows_a_symlink() {
        use std::os::unix::fs::MetadataExt as _;
        let root = ownership_scratch("walk");
        let outside = ownership_scratch("outside");
        std::fs::create_dir_all(root.join("a/b")).expect("nested dirs");
        std::fs::write(root.join("a/b/file"), "x").expect("nested file");
        std::fs::write(root.join("host.txt"), "x").expect("host file");
        std::fs::write(outside.join("foreign.txt"), "x").expect("outside file");
        std::os::unix::fs::symlink(&outside, root.join("link")).expect("symlink");
        let metadata = std::fs::symlink_metadata(&root).expect("root metadata");
        let owner = WorktreeOwner::new(metadata.uid(), metadata.gid());
        assert!(
            ownership_mismatches(&root, owner)
                .expect("the owned tree walks cleanly")
                .is_empty()
        );
        assert!(
            owner.owns(&root).expect("root metadata reads"),
            "the current owner was not recognized"
        );

        let other = WorktreeOwner::new(metadata.uid().wrapping_add(1), metadata.gid());
        let found = ownership_mismatches(&root, other).expect("a mismatched tree walks");
        assert_eq!(
            found,
            vec![
                root.clone(),
                root.join("a"),
                root.join("a/b"),
                root.join("a/b/file"),
                root.join("host.txt"),
                root.join("link"),
            ],
            "the walk was not physical, complete or sorted"
        );
        assert!(
            found.iter().all(|path| path.starts_with(&root)),
            "the walk reported a path outside the root: {found:?}"
        );

        let missing = ownership_mismatches(&root.join("absent"), owner)
            .expect_err("a missing root is an error");
        assert_eq!(missing.path, root.join("absent"));

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn a_mount_whose_source_is_not_on_disk_is_reported_rather_than_created() {
        let paths = WorktreePaths::new(
            Path::new("/nonexistent/.worktrees/abc"),
            Path::new("/nonexistent/demo"),
        );
        let mounts = Mounts::of(&paths, PathBuf::from("/nonexistent/pi-home"), Path::new(""));
        let error = mounts.check().expect_err("nothing exists");
        let sentence = error.to_string();
        assert!(sentence.starts_with("the worktree cannot be mounted: "));
        assert!(sentence.contains("/nonexistent/.worktrees/abc is not there"));
        assert!(sentence.contains("is not there"));
    }
}
