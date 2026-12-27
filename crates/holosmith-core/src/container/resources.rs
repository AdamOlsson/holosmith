//! Host resource directories a session's Pi reads as skills and prompt templates (ADR-0215).

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The subdirectory of the agent directory holding the mounted host resources.
pub const RESOURCES_DIR: &str = "resources";

/// Which Pi resource kind a configured host directory supplies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceKind {
    Skill,
    Prompt,
}

impl ResourceKind {
    /// The directory name under `resources/` for this kind.
    pub fn dir_name(self) -> &'static str {
        match self {
            Self::Skill => "skills",
            Self::Prompt => "prompts",
        }
    }

    /// The Pi launch flag that loads a source of this kind.
    pub fn flag(self) -> &'static str {
        match self {
            Self::Skill => "--skill",
            Self::Prompt => "--prompt-template",
        }
    }
}

/// One configured host source paired with its position in the machine's config list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceSource {
    pub kind: ResourceKind,
    pub index: usize,
    pub host: PathBuf,
}

/// Every configured host source, skills then prompts, index preserving config order.
pub fn configured_resources(
    skill_dirs: &[PathBuf],
    prompt_dirs: &[PathBuf],
) -> Vec<ResourceSource> {
    let skills = skill_dirs
        .iter()
        .enumerate()
        .map(|(index, host)| ResourceSource {
            kind: ResourceKind::Skill,
            index,
            host: host.clone(),
        });
    let prompts = prompt_dirs
        .iter()
        .enumerate()
        .map(|(index, host)| ResourceSource {
            kind: ResourceKind::Prompt,
            index,
            host: host.clone(),
        });
    skills.chain(prompts).collect()
}

/// Where one configured source is mounted inside the agent directory.
pub fn resource_at(home: &Path, kind: ResourceKind, index: usize) -> PathBuf {
    home.join(RESOURCES_DIR)
        .join(kind.dir_name())
        .join(index.to_string())
}

/// Create the empty mount-target directories for `resources` under `home`.
///
/// The controller owns `home`, so the targets exist before Docker binds a host source over them; a target Docker
/// created itself inside the bind-mounted agent directory would be root-owned on the host.
pub fn create_resource_dirs(home: &Path, resources: &[ResourceSource]) -> io::Result<()> {
    for source in resources {
        std::fs::create_dir_all(resource_at(home, source.kind, source.index))?;
    }
    Ok(())
}

/// The `--mount` value that binds `host` at `at`, failing rather than creating a missing source.
///
/// Unlike the `-v` spelling the standard session mounts use, Docker refuses `--mount` when the host path is not
/// there instead of silently making a root-owned empty directory (ADR-0215).
pub fn bind_mount_argument(host: &Path, at: &Path, read_only: bool) -> String {
    let mut argument = format!(
        "type=bind,source={},target={}",
        host.display(),
        at.display()
    );
    if read_only {
        argument.push_str(",readonly");
    }
    argument
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resources_are_indexed_under_their_kind_by_config_order() {
        let home = Path::new("/data/sessions/abc/pi-home");
        let resources = configured_resources(
            &[
                PathBuf::from("/host/skills-a"),
                PathBuf::from("/host/skills-b"),
            ],
            &[PathBuf::from("/host/prompts-a")],
        );
        assert_eq!(
            resources,
            [
                ResourceSource {
                    kind: ResourceKind::Skill,
                    index: 0,
                    host: PathBuf::from("/host/skills-a"),
                },
                ResourceSource {
                    kind: ResourceKind::Skill,
                    index: 1,
                    host: PathBuf::from("/host/skills-b"),
                },
                ResourceSource {
                    kind: ResourceKind::Prompt,
                    index: 0,
                    host: PathBuf::from("/host/prompts-a"),
                },
            ]
        );
        assert_eq!(
            resource_at(home, ResourceKind::Skill, 1),
            Path::new("/data/sessions/abc/pi-home/resources/skills/1")
        );
        assert_eq!(
            resource_at(home, ResourceKind::Prompt, 0),
            Path::new("/data/sessions/abc/pi-home/resources/prompts/0")
        );
        assert_eq!(ResourceKind::Skill.flag(), "--skill");
        assert_eq!(ResourceKind::Prompt.flag(), "--prompt-template");
    }

    #[test]
    fn a_bind_mount_argument_is_readonly_only_when_asked() {
        assert_eq!(
            bind_mount_argument(
                Path::new("/host/skills"),
                Path::new("/container/resources/skills/0"),
                false
            ),
            "type=bind,source=/host/skills,target=/container/resources/skills/0"
        );
        assert_eq!(
            bind_mount_argument(
                Path::new("/host/skills"),
                Path::new("/container/resources/skills/0"),
                true
            ),
            "type=bind,source=/host/skills,target=/container/resources/skills/0,readonly"
        );
    }
}
