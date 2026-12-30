//! The session record a delete keeps: pi's transcript and the launch/exit log, ten per project.
//!
//! A delete destroys everything a session owns — the container, its network, the worktree, the branch, the WIP
//! ref, the row, the event log and the recorded terminal chunks — and it is never refused. What it keeps is this:
//! one directory per deleted session, holding the two things that say what the session *was*.
//!
//! ```text
//! <data>/archive/<project>/<UTC timestamp>-<session id>/
//!   session.log
//!   transcript/<pi's session>.jsonl
//! ```
//!
//! **This is not a backup, and nothing in it can restore a worktree.** It is a record for later analysis — a
//! corpus of what agents were asked to do and what they printed — and the delete never reads it. That distinction
//! is the whole point of the module: the delete used to keep a branch and a WIP ref "for recovery", and a
//! recovery-shaped reason is how a keep-rule gets rebuilt under a new name.
//!
//! **The two files are an allow-list, never a copy of `pi-home`.** A session's `pi-home` carries `auth.json`,
//! `models.json`, `models-store.json` and `mcp.json`, and every one of them holds the session's dummy key
//! material. The transcript is pi's own session file (`<pi-home>/sessions/**/*.jsonl`), flattened into
//! `transcript/` — the level above the file encodes the container's working directory and nothing else — and
//! `session.log` is the launch line and the terminal's bytes ([`crate::exit`]).
//!
//! **Nothing graceful happens first.** A delete is `docker rm --force`, so a transcript may be cut mid-write, and
//! that is accepted: half a transcript is what the corpus can have, and a delete that waited for pi to flush would
//! be a delete that can hang. The archive runs before the removal and its failure is one `warn` — the corpus can
//! have holes, and a delete is never blocked by its own archive.
//!
//! **Ten per project, oldest pruned, pruned after every write.** The timestamp prefix is the order, sorted by name,
//! because it is UTC and fixed-width ([`stamp`]). Ten is a constant and not a config key: it is a retention policy
//! this build chose, and `docs/config.md` names no key for it.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::state::sessions::Session;

/// The directory under the data root every project's archive lives in: `<data>/archive`.
pub const DIR: &str = "archive";

/// The launch/exit log's name inside one archived session, the same name it had under `<data>/sessions/<id>`.
pub const LOG_FILE: &str = crate::exit::LOG_FILE;

/// The directory pi's flattened transcript files are copied into.
pub const TRANSCRIPT: &str = "transcript";

/// How many archived sessions one project keeps. The eleventh write removes the oldest.
pub const KEEP: usize = 10;

/// What one archive could not do.
#[derive(Debug)]
pub enum ArchiveError {
    /// The record could not be written: the directory, the log's copy, or the transcript's. A `pi-home` that holds
    /// neither file is not this error: a record with no log and no transcript is still a directory saying the session
    /// existed ([`write`]).
    Copy { path: PathBuf, detail: String },
    /// The project name is not a project name ([`crate::projects::projects::name_is_valid`]), so there is no directory to
    /// write the record under.
    Project(String),
}

impl fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Copy { path, detail } => {
                write!(
                    f,
                    "the session record {} could not be written: {detail}",
                    path.display()
                )
            }
            Self::Project(project) => write!(
                f,
                "the project name {project:?} is not one this build writes sessions for, so the record has no directory"
            ),
        }
    }
}

impl std::error::Error for ArchiveError {}

/// `<data>/archive`: every project's archived sessions.
pub fn root(data_root: &Path) -> PathBuf {
    data_root.join(DIR)
}

/// Archive `session`'s record under `<data>/archive/<project>/` and prune the project to [`KEEP`].
///
/// Synchronous and `std`-only, like [`crate::git::worktree`]: the caller is the delete's background task, which runs
/// this off its own worker ([`crate::git::deleter`]). `now` is the caller's clock (Unix seconds) for the repository's
/// reason — a test asserts the name it wrote instead of racing the clock.
///
/// A session whose log and transcript are both absent still gets its directory: the record says a session with this
/// id existed and was deleted, which is a fact `session.log` will hold for any session that ever launched (`the
/// launch line` is written before `docker run`).
///
/// The project is checked against [`crate::projects::projects::name_is_valid`], which is the module that owns what a project
/// name is — a dot is legal there, `project add` derives a name from a URL's last segment, and a second alphabet here
/// would silently skip every project called `my.service`. That alphabet is also the traversal guard: it has no
/// separator and refuses `.` and `..`.
pub fn write(data_root: &Path, session: &Session, now: i64) -> Result<PathBuf, ArchiveError> {
    if !crate::projects::projects::name_is_valid(&session.project) {
        return Err(ArchiveError::Project(session.project.clone()));
    }
    let project = root(data_root).join(&session.project);
    let directory = project.join(format!("{}-{}", stamp(now), session.id));
    std::fs::create_dir_all(&directory).map_err(|error| ArchiveError::Copy {
        path: directory.clone(),
        detail: error.to_string(),
    })?;
    copy_log(data_root, session, &directory)?;
    copy_transcripts(data_root, session, &directory)?;
    prune(&project);
    Ok(directory)
}

/// One session's `session.log`, when the session had one.
fn copy_log(data_root: &Path, session: &Session, directory: &Path) -> Result<(), ArchiveError> {
    let source = crate::exit::session_dir(data_root, &session.id).join(LOG_FILE);
    if !source.is_file() {
        return Ok(());
    }
    let target = directory.join(LOG_FILE);
    std::fs::copy(&source, &target).map_err(|error| ArchiveError::Copy {
        path: target,
        detail: error.to_string(),
    })?;
    Ok(())
}

/// pi's transcript files, flattened into `transcript/`.
///
/// The walk is bounded by the directory it starts in and takes only `*.jsonl`: a session's `pi-home` is pi's
/// directory, and this module's allow-list is the whole of what may leave it.
fn copy_transcripts(
    data_root: &Path,
    session: &Session,
    directory: &Path,
) -> Result<(), ArchiveError> {
    let home = crate::agent::home(data_root, &session.id);
    let mut found = Vec::new();
    collect(&home.join("sessions"), &mut found);
    if found.is_empty() {
        return Ok(());
    }
    let target = directory.join(TRANSCRIPT);
    std::fs::create_dir_all(&target).map_err(|error| ArchiveError::Copy {
        path: target.clone(),
        detail: error.to_string(),
    })?;
    found.sort();
    let mut taken: Vec<String> = Vec::new();
    for (source, name) in found {
        let name = unique(&name, &taken);
        taken.push(name.clone());
        let path = target.join(&name);
        std::fs::copy(&source, &path).map_err(|error| ArchiveError::Copy {
            path,
            detail: error.to_string(),
        })?;
    }
    Ok(())
}

/// Every `*.jsonl` file under `directory`, as `(path, file name)`, deepest last.
///
/// A directory that is not there has nothing to find: a session that never launched has no transcript, which is
/// not a failure.
fn collect(directory: &Path, found: &mut Vec<(PathBuf, String)>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            collect(&path, found);
        } else if kind.is_file()
            && path
                .extension()
                .is_some_and(|extension| extension == "jsonl")
            && let Some(name) = path.file_name().and_then(|name| name.to_str())
        {
            let name = name.to_string();
            found.push((path, name));
        }
    }
}

/// `name`, or the first `name-<n>` that is not already `taken`: two transcripts of one pi session in two working
/// directories must not overwrite each other.
fn unique(name: &str, taken: &[String]) -> String {
    if !taken.iter().any(|held| held == name) {
        return name.to_string();
    }
    let stem = name.strip_suffix(".jsonl").unwrap_or(name);
    let mut n = 2;
    loop {
        let candidate = format!("{stem}-{n}.jsonl");
        if !taken.iter().any(|held| held == &candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// Leave the [`KEEP`] most recent directories under one project's archive, oldest removed first.
///
/// By name, because the timestamp prefix is fixed-width UTC and therefore sorts the way time does. A directory this
/// build did not write (an operator's own, a half-made one) is counted only if it sorts among them: the rule is the
/// directory listing, and a prune that refused to run because of one stray name would be a corpus that grows for
/// ever.
fn prune(project: &Path) {
    let Ok(entries) = std::fs::read_dir(project) else {
        return;
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
        .collect();
    names.sort();
    let excess = names.len().saturating_sub(KEEP);
    for name in names.into_iter().take(excess) {
        let path = project.join(&name);
        if let Err(error) = std::fs::remove_dir_all(&path) {
            tracing::warn!(
                target: "holosmith::archive",
                directory = %path.display(),
                %error,
                "an archived session past the retention count could not be removed"
            );
        }
    }
}

/// The archive's size, project by project, for `doctor` to name once.
///
/// Bytes rather than a count: ten transcripts a project is the retention, and what an operator needs to see is the
/// disk it costs. A project directory that cannot be read is not reported — a size nobody could measure is not a
/// size of zero.
pub fn sizes(data_root: &Path) -> Vec<(String, u64)> {
    let Ok(entries) = std::fs::read_dir(root(data_root)) else {
        return Vec::new();
    };
    let mut sizes: Vec<(String, u64)> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| {
            let name = entry.file_name().to_str().map(str::to_string)?;
            Some((name, measure(&entry.path())))
        })
        .collect();
    sizes.sort();
    sizes
}

/// Every byte under `path`, as the filesystem reports it.
fn measure(path: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0;
    for entry in entries.flatten() {
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => total += measure(&entry.path()),
            Ok(_) => {
                total += entry.metadata().map(|metadata| metadata.len()).unwrap_or(0);
            }
            Err(_) => {}
        }
    }
    total
}

/// The UTC timestamp a record's directory is named for: `YYYYMMDDTHHMMSSZ`, one fixed width so names sort by time.
pub fn stamp(now: i64) -> String {
    let (year, month, day, hour, minute, second) = utc_parts(now);
    format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}Z")
}

/// A Unix time as UTC `(year, month, day, hour, minute, second)`.
///
/// `std` has no calendar, and this is the smallest correct arithmetic there is: days since the epoch, then the
/// civil date Howard Hinnant's `civil_from_days` answers — the same algorithm every date library starts from. A
/// clock before 1970 reads as the epoch, [`crate::clock::unix_now`]'s own rule.
fn utc_parts(now: i64) -> (i64, i64, i64, i64, i64, i64) {
    let now = now.max(0);
    let days = now / 86_400;
    let seconds = now % 86_400;
    let (year, month, day) = civil_from_days(days);
    (
        year,
        month,
        day,
        seconds / 3_600,
        (seconds % 3_600) / 60,
        seconds % 60,
    )
}

/// `(year, month, day)` for a count of days since 1970-01-01, proleptic Gregorian.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    // Shift the epoch to 0000-03-01 so a leap day is the last day of the year, which is what makes the month
    // lengths a formula rather than a table.
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stamp_is_the_utc_date_and_time_at_one_width() {
        // 2024-01-02T03:04:05Z, measured: the epoch plus 1704164645 seconds.
        assert_eq!(stamp(1_704_164_645), "20240102T030405Z");
        assert_eq!(stamp(0), "19700101T000000Z");
        // A leap day, and the second either side of it: the arithmetic is the calendar's, not a table's.
        assert_eq!(stamp(1_709_164_800), "20240229T000000Z");
        assert_eq!(stamp(1_709_078_400), "20240228T000000Z");
        assert_eq!(stamp(1_709_251_200), "20240301T000000Z");
        // A clock before 1970 reads as the epoch rather than a negative date.
        assert_eq!(stamp(-5), "19700101T000000Z");
    }

    #[test]
    fn stamps_of_one_year_sort_the_way_time_does() {
        let mut stamps = vec![
            stamp(1_704_164_645),
            stamp(1_700_000_000),
            stamp(1_704_164_644),
        ];
        stamps.sort();
        assert_eq!(
            stamps,
            ["20231114T221320Z", "20240102T030404Z", "20240102T030405Z"]
        );
    }

    /// A scratch data root for one test, removed by [`Scratch`]'s drop so a failed assertion leaves no tree behind.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir()
                .join(format!("holosmith-archive-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).expect("a scratch data root");
            Self(root)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A row with the two fields the archive reads, and nothing else it could be asked about.
    fn session(project: &str, id: &str) -> Session {
        Session {
            id: id.to_string(),
            project: project.to_string(),
            model: "claude-sonnet-4.5".to_string(),
            thinking: "high".to_string(),
            worktree: String::new(),
            base_commit: None,
            status: crate::state::sessions::Status::Stopped,
            status_reason: None,
            status_fetch: None,
            device_notice: None,
            client_key: None,
            network: false,
            created_at: 0,
            last_active_at: 0,
            stopped_at: None,
            usage_in: 0,
            usage_out: 0,
        }
    }

    /// Every name under `directory`, relative to it, sorted: the record's listing as a reader sees it.
    fn listing(directory: &Path) -> Vec<String> {
        fn walk(base: &Path, directory: &Path, found: &mut Vec<String>) {
            let Ok(entries) = std::fs::read_dir(directory) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    walk(base, &path, found);
                } else if let Ok(relative) = path.strip_prefix(base) {
                    found.push(relative.to_string_lossy().into_owned());
                }
            }
        }
        let mut found = Vec::new();
        walk(directory, directory, &mut found);
        found.sort();
        found
    }

    #[test]
    fn a_project_keeps_ten_records_and_the_oldest_goes_first() {
        // The retention, driven through `write` rather than `prune` alone: the count is only true if every archive
        // prunes, so a `write` that stopped calling it would leave eleven records and fail here.
        let scratch = Scratch::new("retention");
        let project = scratch.path().join(DIR).join("holosmith");
        let first = stamp(1_700_000_000);

        for hour in 0..KEEP + 1 {
            let row = session("holosmith", &format!("{hour:016x}"));
            write(scratch.path(), &row, 1_700_000_000 + (hour as i64) * 3_600).expect("one record");
        }

        let mut kept: Vec<String> = std::fs::read_dir(&project)
            .expect("the project's archive reads")
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        kept.sort();
        assert_eq!(kept.len(), KEEP, "the project kept {} records", kept.len());
        assert!(
            !kept.iter().any(|name| name.starts_with(&first)),
            "the oldest record survived the prune: {kept:?}"
        );
    }

    #[test]
    fn a_record_takes_pis_transcripts_flattened_out_of_its_working_directory() {
        // pi writes `<pi-home>/sessions/<working directory>--work--/<session>.jsonl`, and the level above the file is
        // the container's directory rather than anything about the session. The record is one `transcript/`
        // directory holding the files and no level of pi's, however deep the file was.
        let scratch = Scratch::new("flatten");
        let row = session("holosmith", "0123456789abcdef");
        let pi_sessions = crate::agent::home(scratch.path(), &row.id).join("sessions");
        let level = pi_sessions.join("a4f1--work--");
        std::fs::create_dir_all(level.join("deeper")).expect("pi's sessions directory");
        std::fs::write(
            level.join("9c1e.jsonl"),
            "{\"type\":\"session\"}\n{\"type\":\"message\"}\n",
        )
        .expect("the transcript is writable");
        std::fs::write(level.join("deeper/7b2d.jsonl"), "{\"type\":\"session\"}\n")
            .expect("the second transcript is writable");

        let record = write(scratch.path(), &row, 1_700_000_000).expect("the record is written");

        // No `session.log` here — the session never launched — and no `--work--` level anywhere: a name from pi's
        // directory that reached the record would be a directory in this listing.
        assert_eq!(
            listing(&record),
            ["transcript/7b2d.jsonl", "transcript/9c1e.jsonl"]
        );
        assert_eq!(
            std::fs::read_to_string(record.join(TRANSCRIPT).join("9c1e.jsonl"))
                .expect("the flattened transcript is readable"),
            "{\"type\":\"session\"}\n{\"type\":\"message\"}\n"
        );
    }

    #[test]
    fn a_record_takes_no_file_that_carries_key_material() {
        // The allow-list against the four names a session's `pi-home` holds: every one of them carries the dummy key
        // this session spends with, and none may leave the pi-home. The document that makes the model list is a
        // `*.jsonl` inside pi's own directory, so a walk that took every file under `sessions/` and not only those
        // would carry `auth.json` out with the transcript.
        let scratch = Scratch::new("allow-list");
        let row = session("holosmith", "0123456789abcdef");
        let home = crate::agent::home(scratch.path(), &row.id);
        let pi_sessions = home.join("sessions");
        let level = pi_sessions.join("a4f1--work--");
        std::fs::create_dir_all(&level).expect("pi's sessions directory");
        std::fs::write(level.join("9c1e.jsonl"), "{\"type\":\"session\"}\n")
            .expect("the transcript is writable");
        for secret in ["auth.json", "models.json", "models-store.json", "mcp.json"] {
            std::fs::write(home.join(secret), "{\"key\":\"sk-dummy\"}")
                .expect("the pi-home is writable");
            std::fs::write(level.join(secret), "{\"key\":\"sk-dummy\"}")
                .expect("pi's directory is writable");
        }

        let record = write(scratch.path(), &row, 1_700_000_000).expect("the record is written");

        assert_eq!(listing(&record), ["transcript/9c1e.jsonl"]);
    }

    #[test]
    fn a_project_name_with_a_dot_gets_a_record_like_any_other() {
        // `project add` derives a name from a URL's last segment, so `https://host/my.repo` makes `my.repo` a project
        // this build creates. A guard whose alphabet was narrower than `projects::name_is_valid` would refuse every
        // record for it, one `warn` at a time, and the corpus would have a hole nothing surfaced.
        let scratch = Scratch::new("dotted");
        let row = session("my.repo", "0123456789abcdef");

        let record =
            write(scratch.path(), &row, 1_700_000_000).expect("a dotted project is a project");

        assert_eq!(
            record,
            scratch
                .path()
                .join(DIR)
                .join("my.repo")
                .join(format!("{}-0123456789abcdef", stamp(1_700_000_000)))
        );
        assert!(
            record.is_dir(),
            "the dotted project has no directory: {}",
            record.display()
        );
    }

    #[test]
    fn a_name_that_is_not_a_project_gets_no_record() {
        // The other half of the same guard: a name that is not a project name has no directory to write under, and
        // `.` and `..` are refused by the module that owns the rule rather than by this one's alphabet.
        let scratch = Scratch::new("refused");
        for name in ["", "..", "a/b", "a b"] {
            let row = session(name, "0123456789abcdef");
            match write(scratch.path(), &row, 1_700_000_000) {
                Err(ArchiveError::Project(project)) => assert_eq!(project, name),
                other => panic!("{name:?} was written: {other:?}"),
            }
        }
        assert!(
            !scratch.path().join(DIR).exists(),
            "a refused name made a directory under the archive"
        );
    }

    #[test]
    fn a_record_that_cannot_be_written_is_one_error_naming_the_path() {
        // The archive's half of the delete's one `warn` (`tests/delete.rs` drives the deleter's side): a data root
        // that cannot hold the directory answers one error, and its sentence names the path, which is what the log
        // line shows an operator.
        let scratch = Scratch::new("unwritable");
        let blocked = scratch.path().join("blocked");
        std::fs::write(&blocked, "not a directory\n").expect("the blocker is writable");
        let row = session("holosmith", "0123456789abcdef");

        let error = write(&blocked, &row, 1_700_000_000).expect_err("a file is not a data root");

        let ArchiveError::Copy { path, .. } = &error else {
            panic!("a copy failure was not the error: {error:?}");
        };
        assert!(
            error.to_string().contains(&path.display().to_string()),
            "the sentence does not name the path: {error}"
        );
    }

    #[test]
    fn a_second_transcript_of_one_name_gets_its_own_file() {
        let taken = vec!["a.jsonl".to_string()];
        assert_eq!(unique("b.jsonl", &taken), "b.jsonl");
        assert_eq!(unique("a.jsonl", &taken), "a-2.jsonl");
        let twice = vec!["a.jsonl".to_string(), "a-2.jsonl".to_string()];
        assert_eq!(unique("a.jsonl", &twice), "a-3.jsonl");
    }
}
