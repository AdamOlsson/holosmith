//! The Retrospective coverage ledger and incremental selection.
//!
//! The ledger lives at `<data>/retrospect/coverage.json`, keyed by the archived session file's archive directory,
//! filename and content hash. Only `complete` skips a file; `partial` is retried up to two attempts before being
//! capped and surfaced, and `failed` is always retried. The sidecar the parent writes at `/out/coverage.json` is
//! validated all-or-nothing before any entry changes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use holosmith_core::retrospect as shared;

use super::scan::ArchiveFile;

/// One archived session file's identity in the ledger.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct FileKey {
    pub archive: String,
    pub file: String,
    pub sha256: String,
}

/// Whether a file's analysis is complete, partial or failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverageStatus {
    Complete,
    Partial,
    Failed,
}

impl CoverageStatus {
    pub fn from_word(word: &str) -> Option<Self> {
        match word {
            "complete" => Some(Self::Complete),
            "partial" => Some(Self::Partial),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Partial => "partial",
            Self::Failed => "failed",
        }
    }
}

/// One ledger entry for a file identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoverageEntry {
    pub status: CoverageStatus,
    pub report: String,
    pub attempts: u32,
}

/// The coverage ledger: version 1 and a sorted map from file identity to coverage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ledger {
    pub version: u32,
    pub entries: BTreeMap<FileKey, CoverageEntry>,
}

impl Default for Ledger {
    fn default() -> Self {
        Self {
            version: 1,
            entries: BTreeMap::new(),
        }
    }
}

/// A ledger file that could not be read or parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerError {
    pub path: PathBuf,
    pub detail: String,
}

impl fmt::Display for LedgerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the Retrospective coverage ledger {} could not be read ({detail}); repair or remove the file and \
             try again",
            self.path.display(),
            detail = self.detail
        )
    }
}

impl std::error::Error for LedgerError {}

/// One entry of the parent's `/out/coverage.json` sidecar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageSidecarEntry {
    pub archive: String,
    pub file: String,
    pub sha256: String,
    pub status: CoverageStatus,
}

/// The parent's coverage sidecar, validated by shape before it is applied.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CoverageSidecar {
    pub files: Vec<CoverageSidecarEntry>,
}

impl CoverageSidecar {
    pub fn parse(text: &str) -> Result<Self, CoverageError> {
        let value: serde_json::Value = serde_json::from_str(text)
            .map_err(|error| CoverageError::Parse(format!("not valid JSON ({error})")))?;
        let object = value
            .as_object()
            .ok_or_else(|| CoverageError::Parse("the sidecar is not a JSON object".to_string()))?;
        let files = object
            .get("files")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| CoverageError::Parse("the sidecar has no `files` array".to_string()))?;
        let mut seen = BTreeSet::new();
        let mut entries = Vec::with_capacity(files.len());
        for (index, item) in files.iter().enumerate() {
            let entry = item.as_object().ok_or_else(|| {
                CoverageError::Parse(format!("files[{index}] is not a JSON object"))
            })?;
            let string = |key: &str| -> Result<String, CoverageError> {
                entry
                    .get(key)
                    .and_then(serde_json::Value::as_str)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                    .ok_or_else(|| {
                        CoverageError::Parse(format!(
                            "files[{index}].{key} must be a non-empty string"
                        ))
                    })
            };
            let archive = string("archive")?;
            let file = string("file")?;
            let sha256 = string("sha256")?;
            let status_word = string("status")?;
            let status = CoverageStatus::from_word(&status_word).ok_or_else(|| {
                CoverageError::Parse(format!(
                    "files[{index}].status `{status_word}` is not one of complete, partial or failed"
                ))
            })?;
            if archive.contains('/') || file.contains('/') {
                return Err(CoverageError::Parse(format!(
                    "files[{index}] names a path separator in archive or file"
                )));
            }
            if !seen.insert((archive.clone(), file.clone())) {
                return Err(CoverageError::Duplicate { archive, file });
            }
            entries.push(CoverageSidecarEntry {
                archive,
                file,
                sha256,
                status,
            });
        }
        Ok(Self { files: entries })
    }
}

/// A sidecar or application failure; none of these leaves a partial ledger mutation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoverageError {
    Parse(String),
    UnknownFile {
        archive: String,
        file: String,
        sha256: String,
    },
    HashMismatch {
        archive: String,
        file: String,
    },
    Duplicate {
        archive: String,
        file: String,
    },
}

impl fmt::Display for CoverageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(detail) => write!(f, "the coverage sidecar is invalid: {detail}"),
            Self::UnknownFile {
                archive,
                file,
                sha256,
            } => write!(
                f,
                "the coverage sidecar names {archive}/{file} with sha256 {sha256}, which is not a selected file"
            ),
            Self::HashMismatch { archive, file } => write!(
                f,
                "the coverage sidecar's sha256 for {archive}/{file} does not match the selected file"
            ),
            Self::Duplicate { archive, file } => {
                write!(
                    f,
                    "the coverage sidecar names {archive}/{file} more than once"
                )
            }
        }
    }
}

impl std::error::Error for CoverageError {}

/// One selected file skipped because it has already had the partial-attempt cap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CappedPartial {
    pub archive: String,
    pub file: String,
    pub sha256: String,
    pub attempts: u32,
}

/// What one selection run chosen and capped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection<'a> {
    pub selected: Vec<&'a ArchiveFile>,
    pub capped_partial: Vec<CappedPartial>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DiskEntry {
    archive: String,
    file: String,
    sha256: String,
    status: CoverageStatus,
    report: String,
    attempts: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DiskLedger {
    version: u32,
    files: Vec<DiskEntry>,
}

impl Ledger {
    /// Load `<data>/retrospect/coverage.json`; a missing file is the empty ledger, and any unreadable or
    /// invalid file is an error so coverage is never silently discarded.
    pub fn load(data_root: &Path) -> Result<Self, LedgerError> {
        let path = shared::ledger_path(data_root);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => {
                return Err(LedgerError {
                    path,
                    detail: error.to_string(),
                });
            }
        };
        let disk: DiskLedger = serde_json::from_str(&text).map_err(|error| LedgerError {
            path: path.clone(),
            detail: error.to_string(),
        })?;
        if disk.version != 1 {
            return Err(LedgerError {
                path,
                detail: format!("unsupported ledger version {}", disk.version),
            });
        }
        let mut entries = BTreeMap::new();
        for entry in disk.files {
            let key = FileKey {
                archive: entry.archive,
                file: entry.file,
                sha256: entry.sha256,
            };
            if entries
                .insert(
                    key,
                    CoverageEntry {
                        status: entry.status,
                        report: entry.report,
                        attempts: entry.attempts,
                    },
                )
                .is_some()
            {
                return Err(LedgerError {
                    path,
                    detail: "the ledger contains a duplicate file entry".to_string(),
                });
            }
        }
        Ok(Self {
            version: 1,
            entries,
        })
    }

    /// Render the ledger as deterministic JSON: sorted entries, version 1 and a `files` array.
    pub fn to_json(&self) -> String {
        let disk = DiskLedger {
            version: self.version,
            files: self
                .entries
                .iter()
                .map(|(key, entry)| DiskEntry {
                    archive: key.archive.clone(),
                    file: key.file.clone(),
                    sha256: key.sha256.clone(),
                    status: entry.status,
                    report: entry.report.clone(),
                    attempts: entry.attempts,
                })
                .collect(),
        };
        let mut text = serde_json::to_string_pretty(&disk).unwrap_or_default();
        text.push('\n');
        text
    }

    /// Remove entries whose file (or hash) is no longer in the current corpus.
    pub fn prune(&mut self, current: &[ArchiveFile]) {
        let live: BTreeSet<FileKey> = current
            .iter()
            .map(|file| FileKey {
                archive: file.archive.clone(),
                file: file.file.clone(),
                sha256: file.sha256.clone(),
            })
            .collect();
        self.entries.retain(|key, _| live.contains(key));
    }

    /// Choose the files to analyze next and collect capped partial files to surface.
    pub fn select<'a>(&self, files: &'a [ArchiveFile]) -> Selection<'a> {
        let mut selected = Vec::new();
        let mut capped_partial = Vec::new();
        for file in files {
            let key = FileKey {
                archive: file.archive.clone(),
                file: file.file.clone(),
                sha256: file.sha256.clone(),
            };
            match self.entries.get(&key) {
                Some(entry) if entry.status == CoverageStatus::Complete => {}
                Some(entry)
                    if entry.status == CoverageStatus::Partial
                        && entry.attempts >= shared::PARTIAL_ATTEMPT_CAP =>
                {
                    capped_partial.push(CappedPartial {
                        archive: file.archive.clone(),
                        file: file.file.clone(),
                        sha256: file.sha256.clone(),
                        attempts: entry.attempts,
                    });
                }
                _ => selected.push(file),
            }
        }
        Selection {
            selected,
            capped_partial,
        }
    }

    /// Validate `sidecar` against `selected` and apply every entry, all-or-nothing.
    pub fn apply(
        &mut self,
        sidecar: &CoverageSidecar,
        selected: &[ArchiveFile],
        stamp: &str,
    ) -> Result<(), CoverageError> {
        let mut selected_by_pair: BTreeMap<(&str, &str), &str> = BTreeMap::new();
        for file in selected {
            selected_by_pair.insert(
                (file.archive.as_str(), file.file.as_str()),
                file.sha256.as_str(),
            );
        }
        let mut seen = BTreeSet::new();
        for entry in &sidecar.files {
            if !seen.insert((entry.archive.as_str(), entry.file.as_str())) {
                return Err(CoverageError::Duplicate {
                    archive: entry.archive.clone(),
                    file: entry.file.clone(),
                });
            }
            match selected_by_pair.get(&(entry.archive.as_str(), entry.file.as_str())) {
                None => {
                    return Err(CoverageError::UnknownFile {
                        archive: entry.archive.clone(),
                        file: entry.file.clone(),
                        sha256: entry.sha256.clone(),
                    });
                }
                Some(expected) if *expected != entry.sha256 => {
                    return Err(CoverageError::HashMismatch {
                        archive: entry.archive.clone(),
                        file: entry.file.clone(),
                    });
                }
                Some(_) => {}
            }
        }
        for entry in &sidecar.files {
            let key = FileKey {
                archive: entry.archive.clone(),
                file: entry.file.clone(),
                sha256: entry.sha256.clone(),
            };
            let prior = self
                .entries
                .get(&key)
                .map_or(0, |existing| existing.attempts);
            self.entries.insert(
                key,
                CoverageEntry {
                    status: entry.status,
                    report: stamp.to_string(),
                    attempts: prior.saturating_add(1),
                },
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "holosmith-retrospect-ledger-{label}-{}-{}",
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

    fn file(archive: &str, name: &str, sha: &str) -> ArchiveFile {
        ArchiveFile {
            archive: archive.to_string(),
            file: name.to_string(),
            sha256: sha.to_string(),
            host_path: PathBuf::from(format!("/tmp/{archive}/{name}")),
            container_path: format!("/archive/holosmith/{archive}/transcript/{name}"),
            bytes: 10,
        }
    }

    fn sidecar(entries: &[(&str, &str, &str, CoverageStatus)]) -> CoverageSidecar {
        CoverageSidecar {
            files: entries
                .iter()
                .map(|(archive, file, sha, status)| CoverageSidecarEntry {
                    archive: (*archive).to_string(),
                    file: (*file).to_string(),
                    sha256: (*sha).to_string(),
                    status: *status,
                })
                .collect(),
        }
    }

    #[test]
    fn load_missing_is_empty_and_corrupt_is_a_named_error() {
        let scratch = Scratch::new("load");
        let ledger = Ledger::load(&scratch.0).expect("missing ledger");
        assert_eq!(ledger, Ledger::default());
        let path = shared::ledger_path(&scratch.0);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(&path, "not json").expect("corrupt");
        let error = Ledger::load(&scratch.0).expect_err("corrupt ledger");
        assert_eq!(error.path, path);
        assert!(error.to_string().contains("coverage.json"), "{error}");
        assert!(error.to_string().contains("repair or remove"), "{error}");
        std::fs::write(&path, r#"{"version":2,"files":[]}"#).expect("version");
        assert!(Ledger::load(&scratch.0).is_err());
        std::fs::write(
            &path,
            r#"{"version":1,"files":[{"archive":"a","file":"f.jsonl","sha256":"s","status":"unknown","report":"r","attempts":1}]}"#,
        )
        .expect("bad status");
        assert!(Ledger::load(&scratch.0).is_err());
    }

    #[test]
    fn round_trip_is_sorted_and_preserves_entries() {
        let scratch = Scratch::new("roundtrip");
        let mut ledger = Ledger::default();
        let a = file("b-archive", "z.jsonl", "sha2");
        let b = file("a-archive", "a.jsonl", "sha1");
        let c = file("a-archive", "b.jsonl", "sha3");
        ledger
            .apply(
                &sidecar(&[
                    (&a.archive, &a.file, &a.sha256, CoverageStatus::Complete),
                    (&b.archive, &b.file, &b.sha256, CoverageStatus::Partial),
                    (&c.archive, &c.file, &c.sha256, CoverageStatus::Failed),
                ]),
                &[a.clone(), b.clone(), c.clone()],
                "20260101T000000Z",
            )
            .expect("apply");
        let json = ledger.to_json();
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("json");
        assert_eq!(parsed["version"], 1);
        let files = parsed["files"].as_array().expect("files array");
        assert_eq!(files.len(), 3);
        assert_eq!(files[0]["archive"], "a-archive");
        assert_eq!(files[0]["file"], "a.jsonl");
        assert_eq!(files[1]["file"], "b.jsonl");
        assert_eq!(files[2]["archive"], "b-archive");
        assert_eq!(files[0]["status"], "partial");
        let path = shared::ledger_path(&scratch.0);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(&path, json).expect("write");
        let loaded = Ledger::load(&scratch.0).expect("load");
        assert_eq!(loaded, ledger);
    }

    #[test]
    fn prune_removes_gone_files_and_changed_hashes() {
        let _scratch = Scratch::new("prune");
        let mut ledger = Ledger::default();
        let old = file("a", "f.jsonl", "old");
        let kept = file("b", "g.jsonl", "keep");
        ledger
            .apply(
                &sidecar(&[
                    (
                        &old.archive,
                        &old.file,
                        &old.sha256,
                        CoverageStatus::Complete,
                    ),
                    (
                        &kept.archive,
                        &kept.file,
                        &kept.sha256,
                        CoverageStatus::Complete,
                    ),
                ]),
                &[old.clone(), kept.clone()],
                "20260101T000000Z",
            )
            .expect("apply");
        let changed = file("a", "f.jsonl", "new");
        let mut current = vec![changed.clone(), kept.clone()];
        ledger.prune(&current);
        assert_eq!(ledger.entries.len(), 1);
        assert!(ledger.select(&current).selected == vec![&changed]);
        current.pop();
        ledger.prune(&current);
        assert!(ledger.entries.is_empty());
    }

    #[test]
    fn select_skips_complete_retries_failed_and_partial_and_caps_partial_after_two_attempts() {
        let mut ledger = Ledger::default();
        let complete = file("a", "complete.jsonl", "s1");
        let failed = file("a", "failed.jsonl", "s2");
        let partial = file("a", "partial.jsonl", "s3");
        let fresh = file("a", "fresh.jsonl", "s4");
        let selected = [
            complete.clone(),
            failed.clone(),
            partial.clone(),
            fresh.clone(),
        ];
        ledger
            .apply(
                &sidecar(&[
                    (
                        &complete.archive,
                        &complete.file,
                        &complete.sha256,
                        CoverageStatus::Complete,
                    ),
                    (
                        &failed.archive,
                        &failed.file,
                        &failed.sha256,
                        CoverageStatus::Failed,
                    ),
                    (
                        &partial.archive,
                        &partial.file,
                        &partial.sha256,
                        CoverageStatus::Partial,
                    ),
                ]),
                &selected,
                "20260101T000000Z",
            )
            .expect("apply");
        let selection = ledger.select(&selected);
        let chosen: Vec<&str> = selection.selected.iter().map(|f| f.file.as_str()).collect();
        assert_eq!(chosen, ["failed.jsonl", "partial.jsonl", "fresh.jsonl"]);
        assert!(selection.capped_partial.is_empty());

        // Retry failed + partial once more; partial's second attempt hits the cap after applying.
        ledger
            .apply(
                &sidecar(&[
                    (
                        &failed.archive,
                        &failed.file,
                        &failed.sha256,
                        CoverageStatus::Failed,
                    ),
                    (
                        &partial.archive,
                        &partial.file,
                        &partial.sha256,
                        CoverageStatus::Partial,
                    ),
                ]),
                &selected,
                "20260102T000000Z",
            )
            .expect("second apply");
        assert_eq!(ledger.entries.values().map(|e| e.attempts).max(), Some(2));
        let selection = ledger.select(&selected);
        let chosen: Vec<&str> = selection.selected.iter().map(|f| f.file.as_str()).collect();
        assert_eq!(chosen, ["failed.jsonl", "fresh.jsonl"]);
        assert_eq!(selection.capped_partial.len(), 1);
        assert_eq!(selection.capped_partial[0].file, "partial.jsonl");
        assert_eq!(selection.capped_partial[0].attempts, 2);
    }

    #[test]
    fn apply_is_all_or_nothing_and_rejects_unknown_hash_mismatch_and_duplicates() {
        let mut ledger = Ledger::default();
        let good = file("a", "good.jsonl", "s1");
        let selected = vec![good.clone()];
        let before = ledger.clone();

        let unknown = sidecar(&[
            (
                &good.archive,
                &good.file,
                &good.sha256,
                CoverageStatus::Complete,
            ),
            ("a", "missing.jsonl", "s2", CoverageStatus::Complete),
        ]);
        assert!(matches!(
            ledger.apply(&unknown, &selected, "20260101T000000Z"),
            Err(CoverageError::UnknownFile { .. })
        ));
        assert_eq!(ledger, before);

        let mismatch = sidecar(&[(&good.archive, &good.file, "wrong", CoverageStatus::Complete)]);
        assert!(matches!(
            ledger.apply(&mismatch, &selected, "20260101T000000Z"),
            Err(CoverageError::HashMismatch { .. })
        ));
        assert_eq!(ledger, before);

        let duplicate = sidecar(&[
            (
                &good.archive,
                &good.file,
                &good.sha256,
                CoverageStatus::Complete,
            ),
            (
                &good.archive,
                &good.file,
                &good.sha256,
                CoverageStatus::Complete,
            ),
        ]);
        assert!(matches!(
            ledger.apply(&duplicate, &selected, "20260101T000000Z"),
            Err(CoverageError::Duplicate { .. })
        ));
        assert_eq!(ledger, before);

        // Omitted selected files are not marked: the gate file stays absent and selected next time.
        ledger
            .apply(
                &sidecar(&[(
                    &good.archive,
                    &good.file,
                    &good.sha256,
                    CoverageStatus::Complete,
                )]),
                &selected,
                "20260101T000000Z",
            )
            .expect("valid apply");
        assert_eq!(ledger.entries.len(), 1);
        assert_eq!(ledger.entries.values().next().map(|e| e.attempts), Some(1));
    }

    #[test]
    fn sidecar_parse_validates_shape_words_duplicates_and_fields() {
        let valid =
            r#"{"files":[{"archive":"a","file":"f.jsonl","sha256":"s","status":"partial"}]}"#;
        let parsed = CoverageSidecar::parse(valid).expect("valid");
        assert_eq!(parsed.files.len(), 1);
        assert_eq!(parsed.files[0].status, CoverageStatus::Partial);
        for bad in [
            "not json",
            "[]",
            "{}",
            r#"{"files":{}}"#,
            r#"{"files":[{"archive":"a","file":"f","sha256":"s","status":"done"}]}"#,
            r#"{"files":[{"archive":"a","file":"f","sha256":"s"}]}"#,
            r#"{"files":[{"archive":"a/b","file":"f","sha256":"s","status":"complete"}]}"#,
            r#"{"files":[{"archive":"a","file":"f","sha256":"s","status":"complete"},{"archive":"a","file":"f","sha256":"s2","status":"failed"}]}"#,
        ] {
            assert!(CoverageSidecar::parse(bad).is_err(), "{bad}");
        }
    }
}
