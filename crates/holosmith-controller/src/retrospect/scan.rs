//! Enumerate the archived session files a Retrospective may read.
//!
//! The corpus is strictly `<data>/archive/holosmith/*/transcript/*.jsonl`: no other project's archive, no live
//! session directory, no `session.log`, no non-jsonl file and no recursion. Every file is read once to hash it
//! and size it; the parser receives those same bytes later.

use std::fmt;
use std::path::{Path, PathBuf};

use holosmith_core::hash;
use holosmith_core::retrospect as shared;

/// One archived session file, identified for the prompt and the coverage ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveFile {
    /// Archive session directory name, e.g. `20261221T085500Z-0123456789abcdef`.
    pub archive: String,
    /// Basename inside `transcript/`, e.g. `session.jsonl`.
    pub file: String,
    /// Lowercase hex SHA-256 of the file bytes.
    pub sha256: String,
    /// Host path the controller reads.
    pub host_path: PathBuf,
    /// Path inside the Retrospective container.
    pub container_path: String,
    /// Byte length.
    pub bytes: u64,
}

/// Why the archive could not be scanned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanError {
    MissingArchive(PathBuf),
    Io { path: PathBuf, detail: String },
}

impl fmt::Display for ScanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingArchive(path) => write!(
                f,
                "the archived session corpus {} is not a directory",
                path.display()
            ),
            Self::Io { path, detail } => {
                write!(
                    f,
                    "{} could not be read for the Retrospective ({detail})",
                    path.display()
                )
            }
        }
    }
}

impl std::error::Error for ScanError {}

/// Every `*.jsonl` under `<data>/archive/holosmith/*/transcript/`, sorted by `(archive, file)`.
pub fn scan(data_root: &Path) -> Result<Vec<ArchiveFile>, ScanError> {
    let root = shared::corpus_root(data_root);
    if !root.is_dir() {
        return Err(ScanError::MissingArchive(root));
    }
    let entries = std::fs::read_dir(&root).map_err(|error| ScanError::Io {
        path: root.clone(),
        detail: error.to_string(),
    })?;
    let mut archives: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let kind = entry.file_type().ok()?;
            if !kind.is_dir() {
                return None;
            }
            let name = entry.file_name().to_str()?.to_string();
            Some((name, entry.path()))
        })
        .collect();
    archives.sort_by(|a, b| a.0.cmp(&b.0));

    let mut files = Vec::new();
    for (archive, directory) in archives {
        let transcript = directory.join("transcript");
        let Ok(metadata) = std::fs::symlink_metadata(&transcript) else {
            // A session that never launched has no transcript directory; that is not an error.
            continue;
        };
        if !metadata.file_type().is_dir() {
            // A symlink (or any non-directory) at `transcript` is not a real transcript directory and is
            // never followed out of the archive.
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&transcript) else {
            continue;
        };
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|entry| {
                let kind = entry.file_type().ok()?;
                if !kind.is_file() {
                    return None;
                }
                let path = entry.path();
                if path.extension().and_then(|extension| extension.to_str()) != Some("jsonl") {
                    return None;
                }
                Some(entry.file_name().to_str()?.to_string())
            })
            .collect();
        names.sort();
        for file in names {
            let host_path = transcript.join(&file);
            let bytes = std::fs::read(&host_path).map_err(|error| ScanError::Io {
                path: host_path.clone(),
                detail: error.to_string(),
            })?;
            let sha256 = hash::hex(&hash::sha256(&bytes));
            let container_path = format!("{}/{archive}/transcript/{file}", shared::ARCHIVE_AT);
            files.push(ArchiveFile {
                archive: archive.clone(),
                file,
                sha256,
                host_path,
                container_path,
                bytes: bytes.len() as u64,
            });
        }
    }
    files.sort_by(|a, b| a.archive.cmp(&b.archive).then_with(|| a.file.cmp(&b.file)));
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "holosmith-retrospect-scan-{label}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or_default()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("scratch");
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write_file(path: &Path, contents: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        std::fs::write(path, contents).expect("file");
    }

    #[test]
    fn only_the_holosmith_archives_transcript_jsonl_files_are_scanned() {
        let scratch = Scratch::new("scope");
        let data = scratch.0.join("data");
        let archive = data.join("archive");
        write_file(
            &archive.join("holosmith/20260101T000000Z-aaaaaaaaaaaaaaaa/transcript/session.jsonl"),
            "a\n",
        );
        write_file(
            &archive.join("holosmith/20260101T000000Z-aaaaaaaaaaaaaaaa/transcript/child.jsonl"),
            "b\n",
        );
        write_file(
            &archive.join("holosmith/20260101T000000Z-aaaaaaaaaaaaaaaa/session.log"),
            "log\n",
        );
        write_file(
            &archive.join("holosmith/20260101T000000Z-aaaaaaaaaaaaaaaa/transcript/notes.txt"),
            "skip\n",
        );
        write_file(
            &archive
                .join("holosmith/20260101T000000Z-aaaaaaaaaaaaaaaa/transcript/deeper/deep.jsonl"),
            "skip\n",
        );
        write_file(
            &archive.join("other/20260101T000000Z-bbbbbbbbbbbbbbbb/transcript/session.jsonl"),
            "other\n",
        );
        write_file(
            &data.join("sessions/0123456789abcdef/sessions/session.jsonl"),
            "live\n",
        );

        let files = scan(&data).expect("scan");
        let names: Vec<(String, String)> = files
            .iter()
            .map(|file| (file.archive.clone(), file.file.clone()))
            .collect();
        assert_eq!(
            names,
            [
                (
                    "20260101T000000Z-aaaaaaaaaaaaaaaa".to_string(),
                    "child.jsonl".to_string()
                ),
                (
                    "20260101T000000Z-aaaaaaaaaaaaaaaa".to_string(),
                    "session.jsonl".to_string()
                ),
            ]
        );
        let session = &files[1];
        assert_eq!(session.sha256, hash::hex(&hash::sha256(b"a\n")));
        assert_eq!(session.bytes, 2);
        assert_eq!(
            session.container_path,
            "/archive/holosmith/20260101T000000Z-aaaaaaaaaaaaaaaa/transcript/session.jsonl"
        );
        assert_eq!(
            session.host_path,
            archive.join("holosmith/20260101T000000Z-aaaaaaaaaaaaaaaa/transcript/session.jsonl")
        );
    }

    #[test]
    fn a_symlinked_transcript_directory_is_skipped() {
        let scratch = Scratch::new("symlink-transcript");
        let data = scratch.0.join("data");
        let outside = scratch.0.join("outside-transcript");
        write_file(&outside.join("session.jsonl"), "outside\n");
        let archive = data.join("archive/holosmith/20260101T000000Z-aaaaaaaaaaaaaaaa");
        std::fs::create_dir_all(&archive).expect("archive dir");
        std::os::unix::fs::symlink(&outside, archive.join("transcript"))
            .expect("transcript symlink");

        let files = scan(&data).expect("scan");
        assert!(files.is_empty(), "{files:?}");

        // A real transcript directory beside the symlinked one is still scanned.
        let real = data.join("archive/holosmith/20260102T000000Z-bbbbbbbbbbbbbbbb/transcript");
        write_file(&real.join("session.jsonl"), "real\n");
        let files = scan(&data).expect("scan");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].file, "session.jsonl");
        assert_eq!(files[0].archive, "20260102T000000Z-bbbbbbbbbbbbbbbb");
    }

    #[test]
    fn a_missing_archive_root_is_an_error_and_an_empty_one_is_empty() {
        let scratch = Scratch::new("missing");
        let data = scratch.0.join("data");
        let error = scan(&data).expect_err("missing archive root");
        assert_eq!(error, ScanError::MissingArchive(shared::corpus_root(&data)));
        std::fs::create_dir_all(shared::corpus_root(&data)).expect("empty corpus");
        assert!(scan(&data).expect("scan").is_empty());
    }

    #[test]
    fn archives_and_files_are_sorted_deterministically() {
        let scratch = Scratch::new("sort");
        let data = scratch.0.join("data");
        let a = data.join("archive/holosmith/20260102T000000Z-bbbbbbbbbbbbbbbb/transcript");
        let b = data.join("archive/holosmith/20260101T000000Z-aaaaaaaaaaaaaaaa/transcript");
        write_file(&a.join("z.jsonl"), "z");
        write_file(&a.join("a.jsonl"), "a");
        write_file(&b.join("b.jsonl"), "b");
        let files = scan(&data).expect("scan");
        let order: Vec<(&str, &str)> = files
            .iter()
            .map(|file| (file.archive.as_str(), file.file.as_str()))
            .collect();
        assert_eq!(
            order,
            [
                ("20260101T000000Z-aaaaaaaaaaaaaaaa", "b.jsonl"),
                ("20260102T000000Z-bbbbbbbbbbbbbbbb", "a.jsonl"),
                ("20260102T000000Z-bbbbbbbbbbbbbbbb", "z.jsonl"),
            ]
        );
    }
}
