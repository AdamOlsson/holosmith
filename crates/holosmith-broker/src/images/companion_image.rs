//! A companion's recipe image: tag, context and build arguments.
//!
//! A companion is `hs-<project>-<name>:<digest>`, built from the recipe its project's own `[[companion]]` declares,
//! over the same project root context and base image argument as a project's own image. The digest is the SHA-256
//! of the length-prefixed repository name (`hs-<project>-<name>`), the recipe's exact bytes, and the base image's
//! tag, so it moves with the project/name, the recipe or the base and with nothing else — moving a recipe with
//! identical bytes keeps the tag. The build path shares [`super::imagebuild`]'s machine lock, per-image lock and
//! `<data>/images/<repository>.log`, so two builds of one companion cannot overlap and its last failure is readable.
//!
//! The recipe path is validated by [`Companion::validate`] (relative, inside the project, no `..`) before any file
//! is read, and then both the project root and the recipe are canonicalized: a symlink whose target leaves the
//! project is refused like a lexical escape, while a link to a file inside the project is followed. A dangling link
//! is not a file.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use holosmith_core::companion::Companion;

use super::project_image::{self, Build, Unusable};

pub const NAME_PREFIX: &str = "hs-";

/// Validate and resolve one companion recipe into its content-addressed image tag.
///
/// See the module documentation for the exact digest rule: the length-prefixed repository name, the length-prefixed
/// recipe bytes and then the base image's tag as the final segment.
pub fn resolve(
    project_root: &Path,
    project: &str,
    companion: &Companion,
    base_image: &str,
) -> Result<String, Unusable> {
    companion.validate().map_err(|_| Unusable::Empty {
        path: project_root.join(&companion.dockerfile),
    })?;
    if !holosmith_core::project::name_is_valid(project) {
        return Err(Unusable::NameNotDocker {
            project: project.to_string(),
            path: project_root.join(&companion.dockerfile),
        });
    }
    let repository = format!("{NAME_PREFIX}{project}-{}", companion.name);
    if !project_image::repository_name_is_valid(&repository) {
        return Err(Unusable::NameNotDocker {
            project: project.to_string(),
            path: project_root.join(&companion.dockerfile),
        });
    }
    let (recipe, _canonical_root) = confined_recipe(project_root, companion)?;
    let bytes = std::fs::read(&recipe).map_err(|error| Unusable::Unreadable {
        path: recipe.clone(),
        error: error.to_string(),
    })?;
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Err(Unusable::Empty { path: recipe });
    }
    Ok(format!(
        "{repository}:{}",
        crate::images::hex(&crate::images::sha256(&tag_input(
            &repository,
            &bytes,
            base_image
        )))
    ))
}

/// The build description for `companion`, sharing project_image's context and declared arguments.
///
/// The recipe and context are canonicalised by [`confined_recipe`] so a symlink cannot make the build read outside
/// the project either.
pub fn build(
    project_root: &Path,
    companion: &Companion,
    base_image: &str,
) -> Result<Build, Unusable> {
    let (recipe, context) = confined_recipe(project_root, companion)?;
    let bytes = std::fs::read(&recipe).map_err(|error| Unusable::Unreadable {
        path: recipe.clone(),
        error: error.to_string(),
    })?;
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Err(Unusable::Empty { path: recipe });
    }
    Ok(Build {
        recipe,
        context,
        arguments: project_image::declared_arguments(&bytes, base_image),
    })
}

/// The companion recipe's canonical path when it stays under the canonical project root.
fn confined_recipe(
    project_root: &Path,
    companion: &Companion,
) -> Result<(PathBuf, PathBuf), Unusable> {
    let recipe = project_root.join(&companion.dockerfile);
    match std::fs::symlink_metadata(&recipe) {
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Err(Unusable::NotAFile { path: recipe });
        }
        Err(error) => {
            return Err(Unusable::Unreadable {
                path: recipe,
                error: error.to_string(),
            });
        }
        Ok(_) => {}
    }
    let root = std::fs::canonicalize(project_root).map_err(|error| Unusable::Unreadable {
        path: project_root.to_path_buf(),
        error: error.to_string(),
    })?;
    let target = match std::fs::canonicalize(&recipe) {
        Ok(target) => target,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Err(Unusable::NotAFile { path: recipe });
        }
        Err(error) => {
            return Err(Unusable::Unreadable {
                path: recipe,
                error: error.to_string(),
            });
        }
    };
    if !target.starts_with(&root) {
        return Err(Unusable::Unreadable {
            path: recipe,
            error: "the recipe resolves outside the project".to_string(),
        });
    }
    if !std::fs::metadata(&target).is_ok_and(|metadata| metadata.is_file()) {
        return Err(Unusable::NotAFile { path: recipe });
    }
    Ok((target, root))
}

fn tag_input(repository: &str, recipe: &[u8], base_image: &str) -> Vec<u8> {
    let mut input = Vec::new();
    input.extend_from_slice(&(repository.len() as u64).to_be_bytes());
    input.extend_from_slice(repository.as_bytes());
    input.extend_from_slice(&(recipe.len() as u64).to_be_bytes());
    input.extend_from_slice(recipe);
    input.extend_from_slice(base_image.as_bytes());
    input
}

#[cfg(test)]
mod tests {
    use super::*;
    use holosmith_core::device::DeviceName;

    fn scratch(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "holosmith-broker-companion-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("scratch");
        path
    }

    #[test]
    fn a_companion_tag_is_content_addressed_over_name_recipe_and_base() {
        let root = std::env::temp_dir().join(format!(
            "holosmith-broker-companion-tag-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("docker")).expect("dir");
        let recipe = "ARG HOLOSMITH_BASE_IMAGE\nFROM ${HOLOSMITH_BASE_IMAGE}\n";
        std::fs::write(root.join("docker/fire.Dockerfile"), recipe).expect("recipe");
        std::fs::write(root.join("docker/other.Dockerfile"), recipe).expect("recipe");
        let fire = Companion {
            name: "fire".to_string(),
            dockerfile: "docker/fire.Dockerfile".to_string(),
            runtime: None,
            devices: Vec::new(),
        };
        let one = resolve(&root, "demo", &fire, "holosmith-base:test").expect("tag");
        let again = resolve(&root, "demo", &fire, "holosmith-base:test").expect("tag");
        assert_eq!(one, again, "the same companion recipe gave two tags");
        let (repository, digest) = one.split_once(':').expect("tag shape");
        assert_eq!(repository, "hs-demo-fire");
        assert_eq!(digest.len(), 64, "the digest is not a full sha256");
        // The companion name is in the repository half, so one project's two companions never share a tag.
        let mut renamed = fire.clone();
        renamed.name = "water".to_string();
        let other = resolve(&root, "demo", &renamed, "holosmith-base:test").expect("tag");
        assert_ne!(one, other);
        // A moved recipe with identical bytes keeps the tag; changed bytes do not.
        let mut moved = fire.clone();
        moved.dockerfile = "docker/other.Dockerfile".to_string();
        assert_eq!(
            one,
            resolve(&root, "demo", &moved, "holosmith-base:test").expect("tag")
        );
        std::fs::write(
            root.join("docker/fire.Dockerfile"),
            format!("{recipe}# changed\n"),
        )
        .expect("recipe");
        assert_ne!(
            one,
            resolve(&root, "demo", &fire, "holosmith-base:test").expect("tag")
        );
        // A moved base image changes the tag too.
        std::fs::write(root.join("docker/fire.Dockerfile"), recipe).expect("recipe");
        assert_ne!(
            one,
            resolve(&root, "demo", &fire, "holosmith-base:next").expect("tag")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_companion_tag_names_project_and_companion() {
        let root = std::env::temp_dir().join(format!(
            "holosmith-broker-companion-image-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("docker")).expect("dir");
        std::fs::write(
            root.join("docker/fire.Dockerfile"),
            "ARG HOLOSMITH_BASE_IMAGE\nFROM ${HOLOSMITH_BASE_IMAGE}\n",
        )
        .expect("recipe");
        let companion = Companion {
            name: "fire".to_string(),
            dockerfile: "docker/fire.Dockerfile".to_string(),
            runtime: None,
            devices: vec![DeviceName::parse("esp32").expect("device")],
        };
        let tag =
            resolve(&root, "demo", &companion, "holosmith-base:test").expect("companion resolves");
        assert!(tag.starts_with("hs-demo-fire:"));
        let build = build(&root, &companion, "holosmith-base:test").expect("build");
        assert_eq!(build.arguments.len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }
    #[cfg(unix)]
    #[test]
    fn a_recipe_symlink_that_leaves_the_project_is_refused() {
        use std::os::unix::fs::symlink;

        let root = scratch("symlink-escape");
        let project = root.join("project");
        std::fs::create_dir_all(project.join("docker")).expect("project docker");
        let outside = root.join("outside.Dockerfile");
        std::fs::write(&outside, "FROM holosmith-base:test\n").expect("outside recipe");
        symlink(&outside, project.join("docker/link.Dockerfile")).expect("symlink");
        let companion = Companion {
            name: "link".to_string(),
            dockerfile: "docker/link.Dockerfile".to_string(),
            runtime: None,
            devices: Vec::new(),
        };
        let error = resolve(&project, "demo", &companion, "holosmith-base:test")
            .expect_err("an escaping symlink is refused");
        let sentence = error.sentence();
        assert!(sentence.contains("outside the project"), "{sentence}");
        assert!(
            build(&project, &companion, "holosmith-base:test").is_err(),
            "the builder followed a symlink outside the project"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn a_recipe_symlink_inside_the_project_resolves() {
        use std::os::unix::fs::symlink;

        let root = scratch("symlink-inside");
        let project = root.join("project");
        std::fs::create_dir_all(project.join("docker")).expect("project docker");
        std::fs::write(
            project.join("docker/real.Dockerfile"),
            "FROM holosmith-base:test\n",
        )
        .expect("real recipe");
        symlink("real.Dockerfile", project.join("docker/link.Dockerfile")).expect("symlink");
        let companion = Companion {
            name: "link".to_string(),
            dockerfile: "docker/link.Dockerfile".to_string(),
            runtime: None,
            devices: Vec::new(),
        };
        let direct = Companion {
            name: "link".to_string(),
            dockerfile: "docker/real.Dockerfile".to_string(),
            runtime: None,
            devices: Vec::new(),
        };
        assert_eq!(
            resolve(&project, "demo", &companion, "holosmith-base:test").expect("tag"),
            resolve(&project, "demo", &direct, "holosmith-base:test").expect("tag")
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
