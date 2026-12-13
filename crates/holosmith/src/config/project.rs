//! The **project file**: a project's own `holosmith.toml`, the second TOML file this build reads.
//!
//! It is read here, beside the machine's [`crate::config`], because it is the same kind of question and it answers the
//! same kind of sentence: [`Problems`]' positions, one `path:line:col: key: message` per problem, so a bad key is one
//! edit at one place. Only `config/` parses TOML in this build, and that is a rule with a test behind it
//! (`only_the_config_module_names_toml_edit`).
//!
//! What the file is for, who writes it and what a project without one runs are [`crate::projectfile`]'s subject: this
//! module is the reader, and that one is the file's name, its bytes and the two writers that commit it (ADR-0189).

use std::io::ErrorKind;
use std::path::{Component, Path};

use toml_edit::{Document, Key};

use super::{Position, Problem, Problems};
use crate::projectfile::FILE;

/// What a project's own file says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFile {
    /// The recipe's path from the project root: [`crate::projectimage::DEFAULT_RECIPE`] unless the file names
    /// another. Relative, with no `..`, and not absolute — [`read`] refuses the rest.
    pub dockerfile: String,
}

impl Default for ProjectFile {
    /// The file a project that carries none is read as: the default recipe.
    fn default() -> Self {
        Self {
            dockerfile: crate::projectimage::DEFAULT_RECIPE.to_string(),
        }
    }
}

/// What `project_root`'s own file says, or the default when it carries none.
///
/// An absent file is the ordinary case and not a refusal: every project made by this build's two writers has one, and
/// one cloned by a release before this file existed does not. A file that exists and cannot be read, cannot be parsed,
/// names a key this build does not have, or names a path outside the tree is a [`Problems`] — every problem in it at
/// once, each at the key that caused it.
pub fn read(project_root: &Path) -> Result<ProjectFile, Problems> {
    let path = project_root.join(FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(ProjectFile::default()),
        Err(error) => {
            return Err(Problems::new(
                &path,
                vec![Problem::new(
                    None,
                    None,
                    format!(
                        "could not be read ({error}): which image this project's sessions run is in this file"
                    ),
                )],
            ));
        }
    };
    parse(&path, &text)
}

/// Whether `dockerfile` may name a file in a project: a relative path with no `..` in it.
///
/// The tree is the boundary. A repository supplies this value, so `../../etc/passwd` or `/etc/shadow` would be a
/// repository naming a file this machine has, and the tag's digest would then be taken over it — a read outside the
/// project, on a machine whose projects are other people's code. `.` components are harmless and left alone: they
/// resolve inside the tree either way.
fn dockerfile_problem(dockerfile: &str) -> Option<&'static str> {
    if dockerfile.is_empty() {
        return Some("must name a file inside the project, and an empty path names none");
    }
    let path = Path::new(dockerfile);
    if path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, Component::ParentDir | Component::RootDir))
    {
        return Some("must be a path inside the project: no absolute path and no `..`");
    }
    None
}

/// Validate `text` as the project's file at `path`.
///
/// One pass: the document is parsed for its keys' positions, every key is checked against the two this build has, and
/// the one value it reads is taken and confined to the tree. A document that does not parse has no key tree, so a
/// syntax error or a duplicate key is the one problem reported.
fn parse(path: &Path, text: &str) -> Result<ProjectFile, Problems> {
    let document = match Document::parse(text) {
        Ok(document) => document,
        Err(error) => {
            let position = error
                .span()
                .map(|span| Position::at_offset(text, span.start));
            return Err(Problems::new(
                path,
                vec![Problem::new(position, None, error.message().to_string())],
            ));
        }
    };
    let mut problems: Vec<Problem> = Vec::new();
    let mut file = ProjectFile::default();
    // Where the `dockerfile` key is, so a path this build will not take is reported at the line that named it.
    let mut named_at: Option<Position> = None;
    let table = document.as_table();
    for (key, item) in table.iter() {
        let position = table
            .key(key)
            .and_then(Key::span)
            .map(|span| Position::at_offset(text, span.start));
        match key {
            // Generated on create and never read: the directory is the name, and a value nothing reads is a value
            // there is nothing to check.
            "name" => {}
            "dockerfile" => {
                named_at = position;
                let value = item.as_value();
                match value.and_then(toml_edit::Value::as_str) {
                    Some(named) => file.dockerfile = named.to_string(),
                    None => problems.push(Problem::new(
                        position,
                        Some(key.to_string()),
                        format!(
                            "expected a string, found {}",
                            value.map_or("nothing", toml_edit::Value::type_name)
                        ),
                    )),
                }
            }
            unknown => problems.push(Problem::new(
                position,
                Some(unknown.to_string()),
                "unknown key",
            )),
        }
    }
    // After the walk so the value that was read is the one checked, and reported at the key that named it: a path is
    // the project's to write and the refusal has to point at the line to edit.
    if let Some(problem) = dockerfile_problem(&file.dockerfile) {
        problems.push(Problem::new(
            named_at,
            Some("dockerfile".to_string()),
            problem,
        ));
    }
    if problems.is_empty() {
        Ok(file)
    } else {
        Err(Problems::new(path, problems))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    use crate::projectfile::render;

    /// A scratch directory named for the test, made fresh and removed by the test that made it.
    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "holosmith-config-project-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the scratch directory is creatable");
        path
    }

    #[test]
    fn a_project_with_no_file_is_read_as_the_default_recipe() {
        let root = scratch("absent");
        let file = read(&root).expect("an absent file is the default");
        assert_eq!(
            file,
            ProjectFile {
                dockerfile: crate::projectimage::DEFAULT_RECIPE.to_string()
            }
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_generated_file_parses_back_to_the_value_it_was_written_from() {
        for (name, dockerfile) in [
            ("myrepo", "docker/Dockerfile"),
            ("v0.2.1", "docker/other.Dockerfile"),
        ] {
            let root = scratch(&format!("generated-{name}"));
            std::fs::write(root.join(FILE), render(name, dockerfile))
                .expect("the file is writable");
            let file = read(&root).expect("a generated file is valid");
            assert_eq!(
                file,
                ProjectFile {
                    dockerfile: dockerfile.to_string()
                }
            );
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn a_named_recipe_replaces_the_default_and_the_name_is_never_read() {
        let root = scratch("named");
        std::fs::write(
            root.join(FILE),
            "name = \"something-else\"\ndockerfile = \"recipes/agent.Dockerfile\"\n",
        )
        .expect("the file is writable");
        assert_eq!(
            read(&root).expect("a named recipe is valid").dockerfile,
            "recipes/agent.Dockerfile"
        );
        // The name may be anything at all: nothing reads it, so there is nothing to be wrong with it.
        std::fs::write(root.join(FILE), "name = 5\n").expect("the file is writable");
        assert_eq!(
            read(&root).expect("an unread name is not a problem"),
            ProjectFile::default()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_named_path_outside_the_project_is_refused_at_its_own_line() {
        let root = scratch("escape");
        for dockerfile in [
            "../elsewhere.Dockerfile",
            "docker/../../elsewhere.Dockerfile",
            "/etc/Dockerfile",
            "",
        ] {
            std::fs::write(
                root.join(FILE),
                format!("name = \"escape\"\ndockerfile = \"{dockerfile}\"\n"),
            )
            .expect("the file is writable");
            let problems = read(&root).expect_err(dockerfile);
            let sentence = problems.to_string();
            assert!(
                sentence.starts_with(&format!("{}:2:1: dockerfile: ", root.join(FILE).display())),
                "the problem is not at the line that named the path: {sentence}"
            );
            assert!(
                sentence.contains("inside the project"),
                "the sentence does not say the boundary: {sentence}"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_unknown_key_is_refused_with_its_position() {
        let root = scratch("unknown");
        std::fs::write(root.join(FILE), "name = \"a\"\nrecipe = \"x\"\n")
            .expect("the file is writable");
        let problems = read(&root).expect_err("an unknown key is refused");
        assert_eq!(
            problems.to_string(),
            format!(
                "{}:2:1: recipe: unknown key\n1 problem in {}\n",
                root.join(FILE).display(),
                root.join(FILE).display()
            )
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_syntax_error_and_a_wrong_type_are_one_problem_each() {
        let root = scratch("shapes");
        std::fs::write(root.join(FILE), "dockerfile = \n").expect("the file is writable");
        let sentence = read(&root)
            .expect_err("a truncated file is refused")
            .to_string();
        assert!(
            sentence.starts_with(&format!("{}:", root.join(FILE).display())),
            "a syntax error names the file: {sentence}"
        );
        std::fs::write(root.join(FILE), "dockerfile = 1\n").expect("the file is writable");
        let sentence = read(&root).expect_err("a number is not a path").to_string();
        assert!(
            sentence.contains("expected a string, found integer"),
            "the wrong type's sentence says which type it found: {sentence}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
