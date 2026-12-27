//! A project's identity and its own `holosmith.toml`.
//!
//! The project file's parser lives in [`crate::config::project`], because the core library keeps one TOML parser in
//! `config/`. This module owns the file's name and bytes, the default recipe path, and the rules for a project's
//! name.

use std::path::Path;

pub use crate::config::project::{ProjectFile, read};

use crate::device::DeviceName;
use crate::runtime::RuntimeName;

/// The session declarations from a project's own file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionSpec {
    /// The logical runtime the project requests, or `None` for the default runtime.
    pub runtime: Option<RuntimeName>,
    /// Logical device names the project's sessions request from the project file's `[devices]` table.
    pub devices: Vec<DeviceName>,
}

/// The file's name inside a project root.
pub const FILE: &str = "holosmith.toml";

/// The message of the one commit either writer makes, so a project's history reads the same whichever made it.
pub const COMMIT_MESSAGE: &str = "Add holosmith.toml";

/// The recipe's path inside a project when its own file names none: `docker/Dockerfile`.
pub const DEFAULT_RECIPE: &str = "docker/Dockerfile";

/// The directory under the projects root that holds every session's worktree: `<projects>/.worktrees/<id>`.
pub const WORKTREES_DIR: &str = ".worktrees";

/// The longest name a project may take: one path segment derived from `<projects_root>/<name>`.
pub const MAX_NAME_CHARS: usize = 255;

/// The file's own text, as both writers write it: the comment that says which file this is, the generated name and
/// the recipe's path.
pub fn render(name: &str, dockerfile: &str) -> String {
    format!(
        "# {FILE} — this project's own file, committed with it.\n\
         # The machine's config is a different file: /var/lib/holosmith/config.toml.\n\
         name = \"{name}\"          # generated from the directory name; never read\n\
         dockerfile = \"{dockerfile}\"\n"
    )
}

/// Whether `dockerfile` may name a file inside a project: a relative path with no `..` in it.
pub fn recipe_path_problem(dockerfile: &str) -> Option<&'static str> {
    use std::path::Component;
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

/// Whether `name` may address a project: one path segment of letters, digits, `.`, `_` and `-`, 1 to
/// [`MAX_NAME_CHARS`] characters, not `.` or `..`, and not [`WORKTREES_DIR`].
pub fn name_is_valid(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= MAX_NAME_CHARS
        && name != "."
        && name != ".."
        && name != WORKTREES_DIR
        && name.bytes().all(is_name_byte)
}

fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')
}

/// The project name `url` gives: its last path segment, less a trailing `/` and a trailing `.git`, checked
/// against [`name_is_valid`].
pub fn name_from_url(url: &str) -> Result<String, String> {
    let url = url.trim_end_matches('/');
    let segment = url.rsplit('/').next().unwrap_or_default();
    let name = segment.strip_suffix(".git").unwrap_or(segment);
    if name_is_valid(name) {
        return Ok(name.to_string());
    }
    Err(format!(
        "`{url}` names no project: its last path segment, less a trailing `/` and `.git`, is {segment:?}, \
         and a project name is 1 to {MAX_NAME_CHARS} characters of letters, digits, `.`, `_` and `-`, not `.` or \
         `..`, and not `{WORKTREES_DIR}`, which is where the sessions' worktrees live"
    ))
}

/// Why a logical name is not one of this build's names, or `None` when it is.
///
/// A logical name is a project's request vocabulary, not a host path: lowercase ASCII letters, digits, `-` and `_`,
/// starting with a lowercase letter, at most 64 characters.
pub fn logical_name_problem(kind: &str, name: &str) -> Option<String> {
    if name.is_empty() {
        return Some(format!("{kind} must not be empty"));
    }
    if name.len() > 64 {
        return Some(format!("{kind} {name:?} must be at most 64 characters"));
    }
    let mut bytes = name.bytes();
    let first_ok = bytes.next().is_some_and(|byte| byte.is_ascii_lowercase());
    let rest_ok = bytes.all(|byte| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
    });
    if first_ok && rest_ok {
        None
    } else {
        Some(format!(
            "{kind} {name:?} must start with a lowercase letter and hold lowercase letters, digits, `-` and `_`"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_url_names_the_last_segment_less_a_trailing_slash_and_dot_git() {
        for (url, expected) in [
            ("https://github.com/you/project.git", "project"),
            ("https://github.com/you/project", "project"),
            ("https://github.com/you/project/", "project"),
            ("https://github.com/you/project///", "project"),
            ("git@github.com:you/project.git", "project"),
            ("file:///srv/git/my.repo_2-x", "my.repo_2-x"),
            ("/srv/git/plain-path", "plain-path"),
        ] {
            assert_eq!(name_from_url(url).as_deref(), Ok(expected), "{url}");
        }
    }

    #[test]
    fn a_url_with_no_usable_segment_is_refused() {
        for url in [
            "",
            "/",
            "https://github.com/you/..",
            "https://github.com/you/.",
            "https://github.com/you/a b",
        ] {
            let sentence = name_from_url(url).expect_err(url);
            assert!(sentence.contains("names no project"), "{sentence}");
        }
    }

    #[test]
    fn a_name_is_one_path_segment() {
        let longest = "a".repeat(MAX_NAME_CHARS);
        assert!(name_is_valid(&longest));
        assert!(name_is_valid("my.repo_2-x"));
        for name in ["", ".", "..", "a/b", "a b", "proj\nect"] {
            assert!(!name_is_valid(name), "{name:?}");
        }
        assert!(!name_is_valid(&format!("{longest}a")));
    }

    #[test]
    fn the_worktree_directory_is_not_a_project_name() {
        assert!(!name_is_valid(WORKTREES_DIR));
        assert!(name_is_valid("worktrees"));
    }

    #[test]
    fn a_generated_file_parses_back_to_the_value_it_was_written_from() {
        for (name, dockerfile) in [
            ("myrepo", "docker/Dockerfile"),
            ("v0.2.1", "docker/other.Dockerfile"),
        ] {
            assert!(
                render(name, dockerfile).contains(&format!("dockerfile = \"{dockerfile}\"")),
                "the rendered file names the recipe"
            );
        }
    }
}
