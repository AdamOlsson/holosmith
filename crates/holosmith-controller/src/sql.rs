//! Source-level guards shared by repository tests.
//!
//! A repository's SQL lives in one file, and the guard below walks the source tree to keep it there.

/// The guard that keeps a table's SQL in the file that owns it, shared by every repository that
/// has one.
///
/// Two copies of this matcher existed — one in each repository — and had already drifted. Worse,
/// both named their scratch directory `holosmith-guard-{label}-{pid}` with the same labels, and
/// two guards in one crate share the lib-test binary and so the process id: the events guard's
/// `remove_dir_all` deleted the sessions guard's live fixture mid-run. One copy cannot collide
/// with itself, because the table word is part of every directory name it makes (S1).
#[cfg(test)]
pub(crate) mod guard {
    use std::path::{Path, PathBuf};

    /// Every file under `root`, relative to it with `/` separators, and its text.
    ///
    /// The walk several source-level rules share: a table's SQL location, and the rule that
    /// only one function writes a session's state. One copy, because the second caller would
    /// otherwise reimplement the recursion and quietly disagree about, say, `.rs` suffixes.
    pub(crate) fn sources_under(root: &Path) -> Vec<(String, String)> {
        let mut sources = Vec::new();
        let mut pending: Vec<PathBuf> = vec![root.to_path_buf()];
        while let Some(directory) = pending.pop() {
            let Ok(entries) = std::fs::read_dir(&directory) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                let path = entry.path();
                if file_type.is_dir() {
                    pending.push(path);
                } else if file_type.is_file() {
                    let Ok(text) = std::fs::read_to_string(&path) else {
                        continue;
                    };
                    let Ok(relative) = path.strip_prefix(root) else {
                        continue;
                    };
                    sources.push((relative.to_string_lossy().replace('\\', "/"), text));
                }
            }
        }
        sources
    }

    /// One table's guard: its word, the spellings that name it, and the file allowed to hold
    /// them.
    pub(crate) struct Guard {
        /// The bare table name, e.g. `events`. It is also the label of every scratch directory
        /// this guard makes, which is what keeps two guards in one test binary apart.
        table: &'static str,
        /// The one file allowed to name the table in a statement, relative to `src/`.
        repository: &'static str,
        /// The spellings a statement naming the table can take, longest first so a
        /// `delete from …` is reported as itself rather than as `from …`.
        statements: &'static [&'static str],
    }

    impl Guard {
        pub(crate) fn new(
            table: &'static str,
            repository: &'static str,
            statements: &'static [&'static str],
        ) -> Self {
            Self {
                table,
                repository,
                statements,
            }
        }

        /// Every statement naming the table in a file under `root` that is not the repository's,
        /// as `<file>:<line>: <phrase>`.
        pub(crate) fn offenders_under(&self, root: &Path) -> Vec<String> {
            let mut offenders = Vec::new();
            for (file, text) in sources_under(root) {
                if file == self.repository {
                    continue;
                }
                let (normalised, lines) = self.normalise(&text);
                if let Some((at, statement)) = self.statement(&normalised) {
                    let line = lines[normalised[..at].chars().count()];
                    offenders.push(format!("{file}:{line}: {statement}"));
                }
            }
            offenders
        }

        /// A directory of planted files that removes itself, so a test leaves nothing in `/tmp`.
        ///
        /// `purpose` names the test within the table (`planted`, `spelling`); the table word
        /// separates the guards sharing this binary.
        pub(crate) fn temp_dir(&self, purpose: &str) -> TempDir {
            TempDir::new(&format!("{}-{purpose}", self.table))
        }

        /// The first statement normalised `text` holds, as its offset and the phrase that
        /// matched. The phrases are tried in order, so a longer statement is reported as itself
        /// rather than as the shorter one it also contains.
        fn statement(&self, normalised: &str) -> Option<(usize, &'static str)> {
            self.statements
                .iter()
                .find_map(|statement| names_word(normalised, statement).map(|at| (at, *statement)))
        }

        /// A file's text as the guard matches it, and the line of the original each character
        /// came from, so a statement split across lines is still reported where it was written.
        ///
        /// The per-file normalisation is what makes a spelling like `FROM main.<table>` or a
        /// statement broken by a Rust `\`-continuation visible: the patterns are literal, so the
        /// text is rewritten into the one spelling `statements` holds before they are applied.
        fn normalise(&self, text: &str) -> (String, Vec<usize>) {
            let (mut normalised, mut lines) = squashed(&text.to_ascii_lowercase());
            // `FROM main.<table>` is `FROM <table>`: `main` is the schema SQLite attaches by
            // default, and it is not part of the statement the guard names.
            rewrite(
                &mut normalised,
                &mut lines,
                &format!("main.{}", self.table),
                self.table,
            );
            // `INSERT OR REPLACE`/`UPDATE OR IGNORE`: the conflict clause sits between the
            // keyword and the table, and `statements` does not name it.
            for clause in ["or replace ", "or ignore "] {
                for keyword in ["insert ", "update "] {
                    rewrite(
                        &mut normalised,
                        &mut lines,
                        &format!("{keyword}{clause}"),
                        keyword,
                    );
                }
            }
            (normalised, lines)
        }
    }

    /// Where `needle` appears in normalised `haystack` with neither end inside a longer word: the
    /// table word is a statement, and a longer identifier that merely starts with it is not.
    fn names_word(haystack: &str, needle: &str) -> Option<usize> {
        let mut from = 0;
        while let Some(index) = haystack[from..].find(needle) {
            let start = from + index;
            let end = start + needle.len();
            let before = haystack[..start].chars().next_back();
            let after = haystack[end..].chars().next();
            if !before.is_some_and(is_word) && !after.is_some_and(is_word) {
                return Some(start);
            }
            from = start + 1;
        }
        None
    }

    /// `text` with `\`-continuations joined, every run of whitespace collapsed to one space, and
    /// the quoting a word can wear (`"events"`, `` `events` ``, `[events]`, and the backslash
    /// Rust needs to escape a quote inside one) removed.
    ///
    /// `lines[i]` is the line of `text` that character `i` came from, so a statement found in the
    /// squashed text is still reported on the line its first keyword is written on.
    fn squashed(text: &str) -> (String, Vec<usize>) {
        let mut squashed = String::with_capacity(text.len());
        let mut lines = Vec::with_capacity(text.len());
        let mut line = 1;
        let mut characters = text.chars().peekable();
        while let Some(character) = characters.next() {
            // A `\`-continuation is not a break at all: Rust drops the backslash, the newline and
            // the next line's indentation, so the statement's two source lines are one statement
            // here too.
            if character == '\\' && characters.peek() == Some(&'\n') {
                characters.next();
                line += 1;
                while characters
                    .peek()
                    .is_some_and(|next| next.is_whitespace() && *next != '\n')
                {
                    characters.next();
                }
                continue;
            }
            if character == '\n' {
                line += 1;
            }
            if character.is_whitespace() {
                if !squashed.is_empty() && !squashed.ends_with(' ') {
                    squashed.push(' ');
                    lines.push(line);
                }
                continue;
            }
            if matches!(character, '"' | '`' | '[' | ']' | '\\') {
                continue;
            }
            squashed.push(character);
            lines.push(line);
        }
        (squashed, lines)
    }

    /// Replace every `needle` in `normalised` with `replacement`, keeping `lines` — one entry
    /// per character of `normalised` — aligned: a rewritten character keeps the line of the
    /// spelling it replaced.
    fn rewrite(normalised: &mut String, lines: &mut Vec<usize>, needle: &str, replacement: &str) {
        let mut from = 0;
        while let Some(index) = normalised[from..].find(needle) {
            let start = from + index;
            let start_at = normalised[..start].chars().count();
            let line = lines[start_at];
            let needle_chars = needle.chars().count();
            normalised.replace_range(start..start + needle.len(), replacement);
            lines.splice(
                start_at..start_at + needle_chars,
                std::iter::repeat_n(line, replacement.chars().count()),
            );
            from = start + replacement.len();
        }
    }

    fn is_word(character: char) -> bool {
        character.is_ascii_alphanumeric() || character == '_'
    }

    /// A directory of planted files that removes itself, so the tests leave nothing in `/tmp`.
    pub(crate) struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        /// A directory the label names, removing anything a previous run left there.
        ///
        /// The label is the whole name: `Guard::temp_dir` prefixes its table word, so two guards
        /// sharing this test binary cannot collide, and a rule that has no table names its own.
        pub(crate) fn new(label: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("holosmith-guard-{label}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("the planted directory is creatable");
            Self { path }
        }

        pub(crate) fn path(&self) -> &Path {
            &self.path
        }

        /// Write `text` to `file`, creating the directories a nested path names — a rule about a
        /// file like `sessions/state.rs` needs its fixture at that path, not at its basename.
        pub(crate) fn plant(&self, file: &str, text: &str) {
            let path = self.path.join(file);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("the planted directories are creatable");
            }
            std::fs::write(path, text).expect("the planted file is writable");
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}
