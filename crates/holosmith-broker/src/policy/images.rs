//! Image references a request may name: the session base image or a project's recipe image, never arbitrary tags.

use crate::images::{base_image, project_image};
use crate::settings::Settings;

use super::Refusal;

fn is_hex_digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Validate an image name a semantic inspect/exists request names.
///
/// Only `holosmith-base:<version>` (current or the configured base) and an existing project's content-addressed
/// `hs-<project>:<digest>` are known images. Anything else is refused as `unknown_image`.
pub fn validate_image(settings: &Settings, name: &str) -> Result<(), Refusal> {
    let base = base_image();
    if name == base || name == settings.config.base_image {
        return Ok(());
    }
    if let Some((repository, digest)) = name.split_once(':')
        && let Some(project) = repository.strip_prefix(project_image::NAME_PREFIX)
        && holosmith_core::project::name_is_valid(project)
        && is_hex_digest(digest)
    {
        let root = settings.config.projects_root.join(project);
        if root.is_dir()
            && let Ok(resolved) =
                project_image::resolve(&root, project, &settings.config.base_image)
            && resolved.image == name
        {
            return Ok(());
        }
    }
    Err(Refusal::new(
        "unknown_image",
        format!(
            "`{name}` is not the session base image or a project recipe image on this machine (known base image: {base})"
        ),
    ))
}
