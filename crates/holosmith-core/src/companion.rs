//! Project companion declarations.
//!
//! A project's own `holosmith.toml` declares its companion containers as `[[companion]]` entries: a name, a recipe
//! path confined to the project, and optional logical runtime and device names. [`CompanionSet`] is the resolved
//! declaration list a session's controller reads from the host checkout; the broker builds and runs each companion
//! from these typed values and never from free-form Docker arguments.

use std::path::Path;

use crate::config::Problems;
use crate::device::{DeviceName, duplicate_device_problem};
use crate::project::recipe_path_problem;
use crate::runtime::RuntimeName;

/// The companions one project declares, resolved from its own file at the host checkout.
///
/// Declarations are read from `<projects_root>/<project>/holosmith.toml` rather than a session's worktree, so an
/// agent's edit takes effect after the merge and in a new session. A project with no file, or a file with no
/// `[[companion]]` entries, resolves to an empty set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompanionSet {
    companions: Vec<Companion>,
}

impl CompanionSet {
    /// Resolve `project`'s companion declarations from `project_root`'s own file.
    pub fn of(_project: &str, project_root: &Path) -> Result<Self, Problems> {
        let file = crate::config::project::read(project_root)?;
        Ok(Self {
            companions: file.companions,
        })
    }

    /// The declarations in file order.
    pub fn companions(&self) -> &[Companion] {
        &self.companions
    }

    /// Consume the set into its declarations, in file order.
    pub fn into_companions(self) -> Vec<Companion> {
        self.companions
    }
}

/// One companion container declared by a project's `holosmith.toml`.
///
/// The declaration is data and validation only; building and starting the companion belong to the broker and
/// controller. There are no free-form Docker arguments here: the recipe path is confined to the project, and
/// runtime and devices are logical names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Companion {
    /// The companion's name, used as its network alias and its image tag.
    pub name: String,
    /// The recipe path inside the project.
    pub dockerfile: String,
    /// Optional logical runtime name.
    pub runtime: Option<RuntimeName>,
    /// Logical device names requested by the companion.
    pub devices: Vec<DeviceName>,
}

impl Companion {
    /// Validate every declaration field, answering the first problem as a sentence naming the field.
    pub fn validate(&self) -> Result<(), String> {
        self.field_problems()
            .into_iter()
            .next()
            .map_or(Ok(()), |(field, problem)| {
                Err(format!("{field}: {problem}"))
            })
    }

    /// Each invalid field with its name and sentence, in declaration order, for a parser that places
    /// the problem at the field's own key.
    pub(crate) fn field_problems(&self) -> Vec<(&'static str, String)> {
        let mut problems = Vec::new();
        if let Some(problem) = name_problem(&self.name) {
            problems.push(("name", problem.to_string()));
        }
        if let Some(problem) = recipe_path_problem(&self.dockerfile) {
            problems.push(("dockerfile", problem.to_string()));
        }
        if let Some(problem) = duplicate_device_problem(&self.devices) {
            problems.push(("devices", problem));
        }
        problems
    }
}

/// Why `name` cannot name a companion, or `None` when it can.
pub fn name_problem(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return Some("must not be empty");
    }
    if name.chars().count() > crate::project::MAX_NAME_CHARS {
        return Some("must be at most 255 characters");
    }
    if name == "." || name == ".." {
        return Some("must not be `.` or `..`");
    }
    let valid = name
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'));
    if !valid {
        return Some("must hold letters, digits, `.`, `_` and `-` only");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_companion_holds_its_typed_declarations() {
        let companion = Companion {
            name: "firecracker".to_string(),
            dockerfile: "docker/firecracker.Dockerfile".to_string(),
            runtime: Some(RuntimeName::parse("sysbox").expect("a valid runtime")),
            devices: vec![DeviceName::parse("esp32").expect("a valid device")],
        };
        assert_eq!(companion.validate(), Ok(()));
    }

    #[test]
    fn a_companion_set_reads_the_project_file_and_keeps_file_order() {
        let root = std::env::temp_dir().join(format!(
            "holosmith-core-companion-set-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("scratch dir");
        std::fs::write(
            root.join(crate::project::FILE),
            r#"name = "demo"
dockerfile = "docker/Dockerfile"

[[companion]]
name = "firecracker"
dockerfile = "docker/firecracker.Dockerfile"
runtime = "sysbox"
devices = ["esp32"]

[[companion]]
name = "db"
dockerfile = "docker/db.Dockerfile"
"#,
        )
        .expect("project file");
        let set = CompanionSet::of("demo", &root).expect("the project file resolves");
        assert_eq!(set.companions().len(), 2);
        assert!(!set.companions().is_empty());
        assert_eq!(set.companions()[0].name, "firecracker");
        assert_eq!(
            set.companions()[0].runtime,
            Some(RuntimeName::parse("sysbox").expect("valid"))
        );
        assert_eq!(
            set.companions()[0].devices,
            vec![DeviceName::parse("esp32").expect("valid")]
        );
        assert_eq!(set.companions()[1].name, "db");
        assert_eq!(set.companions()[1].runtime, None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_project_with_no_file_or_no_companions_resolves_empty() {
        let root = std::env::temp_dir().join(format!(
            "holosmith-core-companion-empty-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("scratch dir");
        let absent = CompanionSet::of("demo", &root).expect("an absent file is the default");
        assert!(absent.companions().is_empty());
        std::fs::write(
            root.join(crate::project::FILE),
            "dockerfile = \"docker/Dockerfile\"\n",
        )
        .expect("project file");
        let none = CompanionSet::of("demo", &root).expect("no companions");
        assert!(none.companions().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_companion_set_surfaces_unknown_keys_escapes_and_duplicate_names() {
        let root = std::env::temp_dir().join(format!(
            "holosmith-core-companion-refuse-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("scratch dir");
        for (text, named) in [
            (
                "[[companion]]\nname = \"a\"\ndockerfile = \"a.Dockerfile\"\nargs = [\"--privileged\"]\n",
                "companion.0.args: unknown key",
            ),
            (
                "[[companion]]\nname = \"a\"\ndockerfile = \"../outside.Dockerfile\"\n",
                "companion.0.dockerfile: must be a path inside the project",
            ),
            (
                "[[companion]]\nname = \"a\"\ndockerfile = \"a.Dockerfile\"\n\n[[companion]]\nname = \"a\"\ndockerfile = \"b.Dockerfile\"\n",
                "companion.1.name:",
            ),
        ] {
            std::fs::write(root.join(crate::project::FILE), text).expect("project file");
            let sentence = CompanionSet::of("demo", &root)
                .expect_err("the invalid declaration is refused")
                .to_string();
            assert!(sentence.contains(named), "{sentence}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_companion_refuses_a_bad_name_or_recipe_outside_the_project() {
        let bad_name = Companion {
            name: "a/b".to_string(),
            dockerfile: "docker/ok.Dockerfile".to_string(),
            runtime: None,
            devices: Vec::new(),
        };
        assert!(
            bad_name
                .validate()
                .expect_err("a slash is not a name")
                .contains("name")
        );

        let escape = Companion {
            name: "ok".to_string(),
            dockerfile: "../outside.Dockerfile".to_string(),
            runtime: None,
            devices: Vec::new(),
        };
        assert!(
            escape
                .validate()
                .expect_err("an escape is refused")
                .contains("inside the project")
        );
    }
}
