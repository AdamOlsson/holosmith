//! Current reports: titles, listing, atomic writes, retention and the read-only snapshot mount.
//!
//! Reports are `<data>/retrospect/<stamp>.md`; the current ten are visible and read for recurrence, and an
//! eleventh write moves the oldest to `<data>/retrospect/archive/`. Archived reports stay on disk as history and
//! are excluded from listing, reading, snapshots and recurrence.

use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};

use holosmith_core::retrospect as shared;

/// One current report's stamp and derived title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportSummary {
    pub stamp: String,
    pub title: String,
}

/// Why a report could not be read or written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReportError {
    NotFound,
    InvalidStamp(String),
    Io { path: PathBuf, detail: String },
}

impl fmt::Display for ReportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => {
                f.write_str("there is no current retrospective report with that stamp")
            }
            Self::InvalidStamp(stamp) => {
                write!(f, "`{stamp}` is not a valid retrospective report stamp")
            }
            Self::Io { path, detail } => {
                write!(
                    f,
                    "{} could not be read or written ({detail})",
                    path.display()
                )
            }
        }
    }
}

impl std::error::Error for ReportError {}

fn io_error(path: &Path, error: std::io::Error) -> ReportError {
    ReportError::Io {
        path: path.to_path_buf(),
        detail: error.to_string(),
    }
}

fn fallback_title(stamp: &str) -> String {
    format!("Retrospective {stamp}")
}

/// Extract the first ATX H1 title, else the first non-empty line, else `Retrospective <stamp>`.
pub fn report_title(markdown: &str, stamp: &str) -> String {
    let heading = markdown.lines().find_map(|line| {
        let rest = line.strip_prefix("# ")?;
        let title = collapse(rest);
        (!title.is_empty()).then_some(title)
    });
    if let Some(title) = heading {
        return cap(title);
    }
    if let Some(line) = markdown.lines().find(|line| !line.trim().is_empty()) {
        let title =
            collapse(line.trim().trim_start_matches(|character: char| {
                character == '#' || character.is_whitespace()
            }));
        if !title.is_empty() {
            return cap(title);
        }
    }
    fallback_title(stamp)
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cap(title: String) -> String {
    title.chars().take(200).collect()
}

/// Valid current report stamps under `<data>/retrospect`, newest first, at most `limit`.
pub fn list_current(data_root: &Path, limit: usize) -> Vec<ReportSummary> {
    let root = shared::root(data_root);
    let entries = match std::fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => {
            tracing::warn!(
                target: "holosmith::retrospect",
                path = %root.display(),
                %error,
                "the reports directory could not be read"
            );
            return Vec::new();
        }
    };
    let mut reports = Vec::new();
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let path = entry.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("md") {
            continue;
        }
        let Some(stamp) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if !shared::stamp_is_valid(stamp) {
            continue;
        }
        let stamp = stamp.to_string();
        let title = match std::fs::read_to_string(&path) {
            Ok(markdown) => report_title(&markdown, &stamp),
            Err(error) => {
                tracing::warn!(
                    target: "holosmith::retrospect",
                    path = %path.display(),
                    %error,
                    "an unreadable current report is listed with its fallback title"
                );
                fallback_title(&stamp)
            }
        };
        reports.push(ReportSummary { stamp, title });
    }
    reports.sort_by(|a, b| b.stamp.cmp(&a.stamp));
    reports.truncate(limit);
    reports
}

/// Read one current report; an invalid stamp or absent/archived file is [`ReportError::NotFound`].
pub fn read_current(data_root: &Path, stamp: &str) -> Result<String, ReportError> {
    if !shared::stamp_is_valid(stamp) {
        return Err(ReportError::NotFound);
    }
    let path = shared::report_path(data_root, stamp);
    std::fs::read_to_string(&path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            ReportError::NotFound
        } else {
            io_error(&path, error)
        }
    })
}

/// A stamp for a new report at `now`, advancing one second while a current or archived report already has it.
pub fn choose_stamp(now: i64, data_root: &Path) -> String {
    let mut candidate = now;
    for _ in 0..1_000_000 {
        let stamp = crate::archive::stamp(candidate);
        if !shared::report_path(data_root, &stamp).exists()
            && !shared::archived_report_path(data_root, &stamp).exists()
        {
            return stamp;
        }
        candidate = candidate.saturating_add(1);
    }
    crate::archive::stamp(candidate)
}

/// Write `<data>/retrospect/<stamp>.md` via a same-directory temporary file and rename.
pub fn write_report_atomic(
    data_root: &Path,
    stamp: &str,
    markdown: &str,
) -> Result<(), ReportError> {
    if !shared::stamp_is_valid(stamp) {
        return Err(ReportError::InvalidStamp(stamp.to_string()));
    }
    let root = shared::root(data_root);
    std::fs::create_dir_all(&root).map_err(|error| io_error(&root, error))?;
    let target = shared::report_path(data_root, stamp);
    let temp = root.join(format!(".{stamp}.md.tmp"));
    let written = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(markdown.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, &target)
    })();
    if let Err(error) = written {
        let _ = std::fs::remove_file(&temp);
        return Err(io_error(&target, error));
    }
    Ok(())
}

/// Move every current report past [`shared::REPORTS_KEEP`] (oldest first) into `<data>/retrospect/archive/`.
pub fn enforce_retention(data_root: &Path) -> Result<Vec<PathBuf>, ReportError> {
    let mut stamps: Vec<String> = list_current(data_root, usize::MAX)
        .into_iter()
        .map(|summary| summary.stamp)
        .collect();
    if stamps.len() <= shared::REPORTS_KEEP {
        return Ok(Vec::new());
    }
    // list_current is newest first; move the oldest (tail) first.
    stamps.reverse();
    let excess = stamps.len() - shared::REPORTS_KEEP;
    let archive = shared::reports_archive(data_root);
    std::fs::create_dir_all(&archive).map_err(|error| io_error(&archive, error))?;
    let mut moved = Vec::new();
    for stamp in stamps.into_iter().take(excess) {
        let source = shared::report_path(data_root, &stamp);
        let destination = shared::archived_report_path(data_root, &stamp);
        std::fs::rename(&source, &destination).map_err(|error| io_error(&source, error))?;
        moved.push(destination);
    }
    Ok(moved)
}

/// Copy the current reports into `dest` (the staging directory mounted at `/retrospect`), newest first.
pub fn snapshot_current_reports(data_root: &Path, dest: &Path) -> Result<Vec<String>, ReportError> {
    let reports = list_current(data_root, shared::REPORTS_KEEP);
    if dest.exists() {
        std::fs::remove_dir_all(dest).map_err(|error| io_error(dest, error))?;
    }
    std::fs::create_dir_all(dest).map_err(|error| io_error(dest, error))?;
    let mut stamps = Vec::with_capacity(reports.len());
    for summary in reports {
        let source = shared::report_path(data_root, &summary.stamp);
        let target = dest.join(format!("{}.md", summary.stamp));
        std::fs::copy(&source, &target).map_err(|error| io_error(&source, error))?;
        stamps.push(summary.stamp);
    }
    Ok(stamps)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "holosmith-retrospect-reports-{label}-{}-{}",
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

    fn write_current(root: &Path, stamp: &str, text: &str) {
        let dir = shared::root(root);
        std::fs::create_dir_all(&dir).expect("root");
        std::fs::write(shared::report_path(root, stamp), text).expect("report");
    }

    #[test]
    fn title_prefers_an_h1_collapses_whitespace_and_caps_and_falls_back() {
        assert_eq!(
            report_title("#  Hello   world \nbody", "20260101T000000Z"),
            "Hello world"
        );
        assert_eq!(
            report_title("intro\n\n## Sub\n", "20260101T000000Z"),
            "intro"
        );
        assert_eq!(
            report_title("body before\n\n# Heading\n", "20260101T000000Z"),
            "Heading"
        );
        assert_eq!(
            report_title("plain   title\nsecond", "20260101T000000Z"),
            "plain title"
        );
        assert_eq!(
            report_title("### hash title", "20260101T000000Z"),
            "hash title"
        );
        assert_eq!(
            report_title("   \n\n", "20260101T000000Z"),
            "Retrospective 20260101T000000Z"
        );
        let long = format!("# {}\n", "x".repeat(250));
        assert_eq!(report_title(&long, "20260101T000000Z").chars().count(), 200);
    }

    #[test]
    fn listing_is_newest_first_limited_to_current_reports_only() {
        let scratch = Scratch::new("list");
        write_current(&scratch.0, "20260101T000000Z", "# First\n");
        write_current(&scratch.0, "20260103T000000Z", "# Third\n");
        write_current(&scratch.0, "20260102T000000Z", "no heading\n");
        write_current(&scratch.0, "bad", "# ignored\n");
        // Not a current report: an archived report, a coverage file, a temp file.
        let archive = shared::reports_archive(&scratch.0);
        std::fs::create_dir_all(&archive).expect("archive");
        std::fs::write(
            shared::archived_report_path(&scratch.0, "20260104T000000Z"),
            "# Archived\n",
        )
        .expect("archived");
        std::fs::write(shared::ledger_path(&scratch.0), "{}").expect("ledger");
        std::fs::write(
            shared::root(&scratch.0).join(".20260105T000000Z.md.tmp"),
            "# Tmp\n",
        )
        .expect("tmp");
        let listed = list_current(&scratch.0, 10);
        let stamps: Vec<&str> = listed.iter().map(|s| s.stamp.as_str()).collect();
        assert_eq!(
            stamps,
            ["20260103T000000Z", "20260102T000000Z", "20260101T000000Z"]
        );
        assert_eq!(listed[0].title, "Third");
        assert_eq!(listed[1].title, "no heading");
        assert_eq!(list_current(&scratch.0, 2).len(), 2);
    }

    #[test]
    fn read_current_returns_bytes_for_current_and_not_found_for_invalid_absent_or_archived() {
        let scratch = Scratch::new("read");
        write_current(&scratch.0, "20260101T000000Z", "# Hello\nbody\n");
        assert_eq!(
            read_current(&scratch.0, "20260101T000000Z").expect("current"),
            "# Hello\nbody\n"
        );
        for bad in [
            "bad",
            "../20260101T000000Z",
            "20260102T000000Z",
            "20260101T000001Z",
        ] {
            assert!(
                matches!(read_current(&scratch.0, bad), Err(ReportError::NotFound)),
                "{bad}"
            );
        }
        let archived = shared::reports_archive(&scratch.0);
        std::fs::create_dir_all(&archived).expect("archive");
        std::fs::write(
            shared::archived_report_path(&scratch.0, "20260103T000000Z"),
            "# Old\n",
        )
        .expect("archived");
        assert!(matches!(
            read_current(&scratch.0, "20260103T000000Z"),
            Err(ReportError::NotFound)
        ));
    }

    #[test]
    fn consequences_retention_keeps_ten_and_moves_the_oldest_to_archive() {
        let scratch = Scratch::new("retention");
        for day in 1..=10 {
            let stamp = format!("202601{day:02}T000000Z");
            write_current(&scratch.0, &stamp, &format!("# Report {day}\n"));
        }
        assert!(enforce_retention(&scratch.0).expect("at ten").is_empty());
        write_current(&scratch.0, "20260111T000000Z", "# Report 11\n");
        let moved = enforce_retention(&scratch.0).expect("retention");
        assert_eq!(moved.len(), 1);
        assert!(!shared::report_path(&scratch.0, "20260101T000000Z").exists());
        assert_eq!(
            std::fs::read_to_string(shared::archived_report_path(&scratch.0, "20260101T000000Z"))
                .expect("archived"),
            "# Report 1\n"
        );
        let current = list_current(&scratch.0, 100);
        assert_eq!(current.len(), 10);
        assert_eq!(
            current.first().map(|s| s.stamp.as_str()),
            Some("20260111T000000Z")
        );
        assert_eq!(
            current.last().map(|s| s.stamp.as_str()),
            Some("20260102T000000Z")
        );
    }

    #[test]
    fn choose_stamp_advances_past_a_current_or_archived_collision() {
        let scratch = Scratch::new("stamp");
        let now = 1_767_225_600;
        let first = crate::archive::stamp(now);
        assert_eq!(choose_stamp(now, &scratch.0), first);
        write_current(&scratch.0, &first, "# first\n");
        let second = crate::archive::stamp(now + 1);
        assert_eq!(choose_stamp(now, &scratch.0), second);
        std::fs::create_dir_all(shared::reports_archive(&scratch.0)).expect("archive");
        std::fs::write(
            shared::archived_report_path(&scratch.0, &second),
            "# second\n",
        )
        .expect("archived");
        assert_eq!(
            choose_stamp(now, &scratch.0),
            crate::archive::stamp(now + 2)
        );
    }

    #[test]
    fn write_is_atomic_and_rejects_an_invalid_stamp() {
        let scratch = Scratch::new("write");
        assert!(matches!(
            write_report_atomic(&scratch.0, "bad", "x"),
            Err(ReportError::InvalidStamp(_))
        ));
        write_report_atomic(&scratch.0, "20260101T000000Z", "# One\n").expect("write");
        assert_eq!(
            std::fs::read_to_string(shared::report_path(&scratch.0, "20260101T000000Z"))
                .expect("report"),
            "# One\n"
        );
        let leftovers: Vec<_> = std::fs::read_dir(shared::root(&scratch.0))
            .expect("root")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn snapshot_copies_only_current_reports_and_excludes_archive_and_ledger() {
        let scratch = Scratch::new("snapshot");
        write_current(&scratch.0, "20260101T000000Z", "# First\n");
        write_current(&scratch.0, "20260102T000000Z", "# Second\n");
        let archive = shared::reports_archive(&scratch.0);
        std::fs::create_dir_all(&archive).expect("archive");
        std::fs::write(
            shared::archived_report_path(&scratch.0, "20250101T000000Z"),
            "# Old\n",
        )
        .expect("archived");
        std::fs::write(shared::ledger_path(&scratch.0), "{}").expect("ledger");
        let dest = scratch.0.join("staging/reports");
        std::fs::create_dir_all(&dest).expect("stale dest");
        std::fs::write(dest.join("stale.md"), "stale").expect("stale");
        let stamps = snapshot_current_reports(&scratch.0, &dest).expect("snapshot");
        assert_eq!(stamps, ["20260102T000000Z", "20260101T000000Z"]);
        let mut names: Vec<String> = std::fs::read_dir(&dest)
            .expect("dest")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["20260101T000000Z.md", "20260102T000000Z.md"]);
    }
}
