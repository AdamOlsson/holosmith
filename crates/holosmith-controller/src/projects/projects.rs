//! What a project's name is, and the name a repository address gives it.
//!
//! A project is a repository directly inside the projects root (the glossary's **Project**), and the name a
//! session is created against is the directory's own name. Two rules about that name live here so that the
//! create path and the command line cannot spell them twice:
//!
//! - **A name is one path segment** ([`name_is_valid`]): 1 to [`MAX_NAME_CHARS`] characters of letters,
//!   digits, `.`, `_` and `-`, neither `.` nor `..`, and not the reserved `.worktrees`. That is what keeps
//!   `<projects_root>/<name>` inside the projects root and out of the directory the worktrees live in, so it is the
//!   same rule whether the name arrived in a create's body or beside a URL.
//! - **A name can be derived from the address it was cloned from** ([`name_from_url`]): the URL's last path
//!   segment, less a trailing `/` and a trailing `.git`. `holosmith project add` derives rather than asks,
//!   because the name is what the new-session form takes and a reader who has to invent it can invent one the
//!   create refuses (ADR-0096).
//!
//! Nothing here reads a repository, runs git or writes a file: whether what a name points at may be mounted is
//! [`crate::git::worktree::refuse`]'s question, and the clone itself is `commands::project`'s.

pub use holosmith_core::project::{MAX_NAME_CHARS, name_from_url, name_is_valid};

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

    /// A URL with no usable segment is refused with a sentence rather than answered with a name nobody typed.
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

    /// The rule itself, at its two edges: the longest name is one character from refused, and the three
    /// segments that would leave the projects root — or land in its worktree directory — are refused.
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

    /// The reserved directory is not a name, though it spells like one: it is where the session worktrees live, so
    /// a project there is one no list and no report would ever show.
    #[test]
    fn the_worktree_directory_is_not_a_project_name() {
        assert!(!name_is_valid(crate::git::worktree::WORKTREES));
        assert!(name_is_valid("worktrees"));
    }
}
