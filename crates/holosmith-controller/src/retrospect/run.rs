//! The background half of one Retrospective run: staging, container call, validation and all-or-nothing commit.

use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use holosmith_core::broker_protocol::{Operation, Outcome};
use holosmith_core::hash;
use holosmith_core::retrospect as shared;

use crate::agent as session_agent;
use crate::broker_client::BrokerPort;
use crate::key::{self, Store as KeyStore};

use super::ledger::{CappedPartial, CoverageSidecar, Ledger};
use super::{ArchiveFile, Retrospective, parser, prompt, reports};

const CLEANUP_WARN: &str = "the Retrospective staging directory could not be removed after its run";

/// The agent definition the Retrospective parent dispatches for each archived session file.
pub const REVIEWER_AGENT_NAME: &str = "retrospective-reviewer";
/// Where the reviewer agent definition lives under the Retrospective's pi-home.
pub const REVIEWER_AGENT_FILE: &str = "agents/retrospective-reviewer.md";
/// Where the JSONL record-slicing extension lives under the Retrospective's pi-home.
pub const SLICE_EXTENSION_FILE: &str = "extensions/retrospect-slice/index.js";
/// The reviewer agent definition, embedded so the controller needs no `prompts/` beside the binary.
pub const REVIEWER_AGENT: &str = include_str!("../../../../prompts/retrospect-reviewer.md");
/// The `read_jsonl_record` extension the reviewer agent loads, embedded for the same reason.
pub const SLICE_EXTENSION: &str = include_str!("../../../../prompts/retrospect-slice.js");

/// Run one Retrospective to completion and finish the in-memory state, always cleaning up.
pub async fn execute(
    retrospect: Retrospective,
    broker: Arc<dyn BrokerPort>,
    selected: Vec<ArchiveFile>,
    mut ledger: Ledger,
    capped_partial: Vec<CappedPartial>,
) {
    let store = KeyStore::from_data_root(&retrospect.data_root);
    let outcome = run_inner(
        &retrospect,
        broker,
        &store,
        &selected,
        &mut ledger,
        &capped_partial,
    )
    .await;
    let staging = shared::staging(&retrospect.data_root);
    if let Err(error) = std::fs::remove_dir_all(&staging)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(
            target: "holosmith::retrospect",
            path = %staging.display(),
            %error,
            "{CLEANUP_WARN}"
        );
    }
    if let Err(error) = store.revoke(shared::KEY_ID) {
        tracing::warn!(
            target: "holosmith::retrospect",
            %error,
            "the Retrospective dummy key could not be revoked after its run"
        );
    }
    match outcome {
        Ok(()) => {
            retrospect.finish_success();
            tracing::debug!(
                target: "holosmith::retrospect",
                files = selected.len(),
                "the Retrospective report was committed"
            );
        }
        Err(sentence) => {
            tracing::error!(
                target: "holosmith::retrospect",
                sentence = %sentence,
                "the Retrospective failed"
            );
            retrospect.finish_failure(sentence);
        }
    }
}

async fn run_inner(
    retrospect: &Retrospective,
    broker: Arc<dyn BrokerPort>,
    store: &KeyStore,
    selected: &[ArchiveFile],
    ledger: &mut Ledger,
    capped_partial: &[CappedPartial],
) -> Result<(), String> {
    let data_root = &retrospect.data_root;
    let staging = shared::staging(data_root);
    if staging.exists() {
        std::fs::remove_dir_all(&staging).map_err(|error| {
            format!(
                "the Retrospective staging directory {} could not be cleared ({error})",
                staging.display()
            )
        })?;
    }
    let out = shared::out_dir(data_root);
    let pi_home = shared::pi_home(data_root);
    std::fs::create_dir_all(&pi_home).map_err(|error| {
        format!(
            "the Retrospective output directory {} could not be created ({error})",
            pi_home.display()
        )
    })?;
    let resources = holosmith_core::container::configured_resources(
        &retrospect.agent.skill_dirs,
        &retrospect.agent.prompt_dirs,
    );
    holosmith_core::container::create_resource_dirs(&pi_home, &resources).map_err(|error| {
        format!(
            "the Retrospective resource mount targets in {} could not be created ({error})",
            pi_home.display()
        )
    })?;
    let append_path = pi_home.join(session_agent::APPEND_SYSTEM_FILE);
    std::fs::write(&append_path, session_agent::APPEND_SYSTEM).map_err(|error| {
        format!(
            "the Retrospective append file {} could not be written ({error})",
            append_path.display()
        )
    })?;
    write_staged(
        &pi_home.join(REVIEWER_AGENT_FILE),
        REVIEWER_AGENT,
        "reviewer agent definition",
    )?;
    write_staged(
        &pi_home.join(SLICE_EXTENSION_FILE),
        SLICE_EXTENSION,
        "record slicing extension",
    )?;
    let subagent_config_path = pi_home.join(session_agent::SUBAGENT_CONFIG);
    if let Some(parent) = subagent_config_path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            format!(
                "the Retrospective delegation config directory {} could not be created ({error})",
                parent.display()
            )
        })?;
    }
    std::fs::write(
        &subagent_config_path,
        session_agent::subagent_config(&retrospect.agent),
    )
    .map_err(|error| {
        format!(
            "the Retrospective delegation config {} could not be written ({error})",
            subagent_config_path.display()
        )
    })?;

    let current_reports = reports::list_current(data_root, shared::REPORTS_KEEP);
    reports::snapshot_current_reports(data_root, &shared::reports_snapshot(data_root))
        .map_err(|error| format!("the current reports could not be staged: {error}"))?;

    let mut rows = Vec::with_capacity(selected.len());
    for file in selected {
        let bytes = std::fs::read(&file.host_path).map_err(|error| {
            format!(
                "the archived session file {} could not be read ({error})",
                file.host_path.display()
            )
        })?;
        let actual = hash::hex(&hash::sha256(&bytes));
        if actual != file.sha256 {
            return Err(format!(
                "the archived session file {} changed after it was selected; trigger the Retrospective again",
                file.host_path.display()
            ));
        }
        rows.push(parser::metrics_for(file, &bytes));
    }
    let table = parser::render_table(&rows);
    let rendered = prompt::render(&prompt::PromptContext {
        files: selected,
        rows: &rows,
        table,
        current_reports: &current_reports,
        capped_partial,
    })
    .map_err(|error| format!("the Retrospective prompt could not be rendered: {error}"))?;
    let prompt_path = out.join(shared::PROMPT_FILE);
    std::fs::write(&prompt_path, &rendered.parent).map_err(|error| {
        format!(
            "the Retrospective prompt {} could not be written ({error})",
            prompt_path.display()
        )
    })?;

    let dummy = store
        .dummy_for(shared::KEY_ID)
        .map_err(|error| format!("the Retrospective's dummy key could not be stored ({error})"))?;
    let secrets = store.load().map_err(|error| {
        format!(
            "the key store {} could not be read ({error}); repair or remove it and try again",
            store.path().display()
        )
    })?;
    let models_path = pi_home.join("models.json");
    std::fs::write(&models_path, key::models(&secrets, &dummy)).map_err(|error| {
        format!(
            "the Retrospective's models file {} could not be written ({error})",
            models_path.display()
        )
    })?;
    let settings = serde_json::json!({
        "defaultProvider": shared::PROVIDER,
        "defaultModel": shared::MODEL_ID,
        "defaultThinkingLevel": shared::THINKING,
    });
    let mut settings_text = serde_json::to_string_pretty(&settings).unwrap_or_default();
    settings_text.push('\n');
    let settings_path = pi_home.join("settings.json");
    std::fs::write(&settings_path, settings_text).map_err(|error| {
        format!(
            "the Retrospective's settings file {} could not be written ({error})",
            settings_path.display()
        )
    })?;

    match broker.request(Operation::RunRetrospect).await {
        Ok(Outcome::Retrospect {
            exit_code,
            diagnostics,
        }) => {
            if exit_code != 0 {
                return Err(exit_sentence(exit_code, &diagnostics));
            }
        }
        Ok(other) => {
            return Err(format!(
                "the broker answered {other:?} instead of a Retrospective result"
            ));
        }
        Err(error) => {
            return Err(format!(
                "the Retrospective run could not complete: {}",
                error.sentence()
            ));
        }
    }

    let report_path = out.join(shared::REPORT_FILE);
    require_regular_out_file(&report_path, "report")?;
    let report_bytes = std::fs::read(&report_path).map_err(|error| {
        format!(
            "the Retrospective did not leave a readable report at {} ({error})",
            report_path.display()
        )
    })?;
    let report = String::from_utf8(report_bytes).map_err(|_| {
        format!(
            "the Retrospective report {} is not valid UTF-8",
            report_path.display()
        )
    })?;
    if report.trim().is_empty() {
        return Err(format!(
            "the Retrospective left an empty report at {}",
            report_path.display()
        ));
    }
    let coverage_path = out.join(shared::COVERAGE_FILE);
    require_regular_out_file(&coverage_path, "coverage sidecar")?;
    let sidecar_text = std::fs::read_to_string(&coverage_path).map_err(|error| {
        format!(
            "the Retrospective did not leave a readable coverage sidecar at {} ({error})",
            coverage_path.display()
        )
    })?;
    let sidecar = CoverageSidecar::parse(&sidecar_text).map_err(|error| {
        format!(
            "the Retrospective coverage sidecar {} is invalid: {error}",
            coverage_path.display()
        )
    })?;
    let stamp = reports::choose_stamp(crate::clock::unix_now(), data_root);
    ledger.apply(&sidecar, selected, &stamp).map_err(|error| {
        format!("the Retrospective coverage sidecar could not be applied: {error}")
    })?;
    commit(data_root, &stamp, &report, &ledger.to_json())?;
    if let Err(error) = reports::enforce_retention(data_root) {
        tracing::warn!(
            target: "holosmith::retrospect",
            %error,
            "report retention could not move an older report to the archive; the new report and ledger are committed"
        );
    }
    Ok(())
}

/// Refuse a `/out` file that is not a regular file: the agent owns `/out`, so a symlink, FIFO, directory or
/// device there must not be followed or read as the report or coverage sidecar.
fn require_regular_out_file(path: &Path, label: &str) -> Result<(), String> {
    let metadata = std::fs::symlink_metadata(path).map_err(|error| {
        format!(
            "the Retrospective did not leave a readable {label} at {} ({error})",
            path.display()
        )
    })?;
    if !metadata.file_type().is_file() {
        return Err(format!(
            "the Retrospective {label} {} is not a regular file: a symlink, directory, FIFO or device is refused",
            path.display()
        ));
    }
    Ok(())
}

fn exit_sentence(exit_code: i32, diagnostics: &str) -> String {
    match diagnostics
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
    {
        Some(line) => format!("the Retrospective exited with code {exit_code}: {line}"),
        None => format!("the Retrospective exited with code {exit_code}"),
    }
}

/// Write one staged Retrospective support file under `/out/pi-home`, creating its parent directories.
fn write_staged(path: &Path, contents: &str, label: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            format!(
                "the Retrospective {label} directory {} could not be created ({error})",
                parent.display()
            )
        })?;
    }
    std::fs::write(path, contents).map_err(|error| {
        format!(
            "the Retrospective {label} {} could not be written ({error})",
            path.display()
        )
    })
}

fn write_temp(path: &Path, contents: &str) -> std::io::Result<()> {
    let mut file = std::fs::File::create(path)?;
    file.write_all(contents.as_bytes())?;
    file.sync_all()?;
    Ok(())
}

/// Commit the report and coverage ledger as two same-directory atomic renames with a report rollback if the
/// second fails; a crash between renames leaves a report the next run re-analyzes rather than corrupt state.
fn commit(data_root: &Path, stamp: &str, report: &str, ledger_json: &str) -> Result<(), String> {
    let root = shared::root(data_root);
    std::fs::create_dir_all(&root).map_err(|error| {
        format!(
            "the Retrospective directory {} could not be created ({error})",
            root.display()
        )
    })?;
    let report_temp = root.join(format!(".{stamp}.md.tmp"));
    let ledger_temp = root.join(".coverage.json.tmp");
    let report_path = shared::report_path(data_root, stamp);
    let ledger_path = shared::ledger_path(data_root);
    if let Err(error) = write_temp(&report_temp, report) {
        let _ = std::fs::remove_file(&report_temp);
        return Err(format!(
            "the Retrospective report {} could not be staged ({error})",
            report_path.display()
        ));
    }
    if let Err(error) = write_temp(&ledger_temp, ledger_json) {
        let _ = std::fs::remove_file(&report_temp);
        let _ = std::fs::remove_file(&ledger_temp);
        return Err(format!(
            "the Retrospective ledger {} could not be staged ({error})",
            ledger_path.display()
        ));
    }
    if let Err(error) = std::fs::rename(&report_temp, &report_path) {
        let _ = std::fs::remove_file(&report_temp);
        let _ = std::fs::remove_file(&ledger_temp);
        return Err(format!(
            "the Retrospective report {} could not be written ({error})",
            report_path.display()
        ));
    }
    if let Err(error) = std::fs::rename(&ledger_temp, &ledger_path) {
        let _ = std::fs::remove_file(&report_path);
        let _ = std::fs::remove_file(&ledger_temp);
        return Err(format!(
            "the Retrospective ledger {} could not be written ({error}); the report was rolled back",
            ledger_path.display()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use super::*;
    use crate::key::Store;
    use crate::retrospect::CoverageStatus;
    use crate::retrospect::TriggerOutcome;
    use crate::retrospect::scan;

    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "holosmith-retrospect-run-{label}-{}-{}",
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

    fn seed(label: &str) -> (Scratch, std::path::PathBuf, Vec<ArchiveFile>) {
        let scratch = Scratch::new(label);
        let data = scratch.0.join("data");
        let projects = scratch.0.join("projects");
        std::fs::create_dir_all(projects.join("holosmith")).expect("checkout");
        let transcript =
            data.join("archive/holosmith/20260101T000000Z-0123456789abcdef/transcript");
        std::fs::create_dir_all(&transcript).expect("archive");
        let bytes = b"{\"type\":\"session\",\"timestamp\":\"2026-01-01T00:00:00Z\"}\n";
        std::fs::write(transcript.join("session.jsonl"), bytes).expect("transcript");
        let files = scan::scan(&data).expect("scan");
        let store = Store::from_data_root(&data);
        store
            .set_provider(shared::PROVIDER, "real-provider-key")
            .expect("provider key");
        (scratch, projects, files)
    }

    fn file_row(file: &ArchiveFile) -> String {
        format!(
            "{{\"files\":[{{\"archive\":\"{}\",\"file\":\"{}\",\"sha256\":\"{}\",\"status\":\"complete\"}}]}}",
            file.archive, file.file, file.sha256
        )
    }

    fn write_out(data_root: &Path, report: &str, coverage: &str) {
        let out = shared::out_dir(data_root);
        std::fs::create_dir_all(&out).expect("out");
        if !report.is_empty() {
            std::fs::write(out.join(shared::REPORT_FILE), report).expect("report");
        }
        std::fs::write(out.join(shared::COVERAGE_FILE), coverage).expect("coverage");
    }

    fn write_out_with_symlinks(
        data_root: &Path,
        report: &str,
        coverage: &str,
        report_link: Option<std::path::PathBuf>,
        coverage_link: Option<std::path::PathBuf>,
    ) {
        let out = shared::out_dir(data_root);
        std::fs::create_dir_all(&out).expect("out");
        let report_path = out.join(shared::REPORT_FILE);
        let coverage_path = out.join(shared::COVERAGE_FILE);
        let _ = std::fs::remove_file(&report_path);
        let _ = std::fs::remove_file(&coverage_path);
        if let Some(target) = report_link {
            std::os::unix::fs::symlink(target, &report_path).expect("report symlink");
        } else {
            std::fs::write(&report_path, report).expect("report");
        }
        if let Some(target) = coverage_link {
            std::os::unix::fs::symlink(target, &coverage_path).expect("coverage symlink");
        } else {
            std::fs::write(&coverage_path, coverage).expect("coverage");
        }
    }

    #[derive(Debug)]
    struct ScriptBroker {
        inner: crate::broker_client::FakeBroker,
        data_root: std::path::PathBuf,
        script: Mutex<Option<(String, String)>>,
        symlinks: Mutex<Option<(Option<std::path::PathBuf>, Option<std::path::PathBuf>)>>,
        operations: Mutex<Vec<Operation>>,
    }

    impl ScriptBroker {
        fn new(data_root: &Path, report: &str, coverage: &str) -> Self {
            Self {
                inner: crate::broker_client::FakeBroker::new(),
                data_root: data_root.to_path_buf(),
                script: Mutex::new(Some((report.to_string(), coverage.to_string()))),
                symlinks: Mutex::new(None),
                operations: Mutex::new(Vec::new()),
            }
        }

        fn set(&self, report: &str, coverage: &str) {
            *self.script.lock().expect("lock") = Some((report.to_string(), coverage.to_string()));
        }

        fn set_symlinks(
            &self,
            report: Option<std::path::PathBuf>,
            coverage: Option<std::path::PathBuf>,
        ) {
            *self.symlinks.lock().expect("lock") = Some((report, coverage));
        }

        fn operations(&self) -> Vec<Operation> {
            self.operations.lock().expect("lock").clone()
        }
    }

    impl BrokerPort for ScriptBroker {
        fn request<'a>(
            &'a self,
            operation: Operation,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<Output = Result<Outcome, crate::broker_client::BrokerError>>
                    + Send
                    + 'a,
            >,
        > {
            Box::pin(async move {
                self.operations
                    .lock()
                    .expect("lock")
                    .push(operation.clone());
                if matches!(operation, Operation::RunRetrospect) {
                    let script = self.script.lock().expect("lock").clone();
                    let links = self.symlinks.lock().expect("lock").clone();
                    if let (Some((report, coverage)), Some((report_link, coverage_link))) =
                        (script, links)
                    {
                        write_out_with_symlinks(
                            &self.data_root,
                            &report,
                            &coverage,
                            report_link,
                            coverage_link,
                        );
                    } else if let Some((report, coverage)) =
                        self.script.lock().expect("lock").clone()
                    {
                        write_out(&self.data_root, &report, &coverage);
                    }
                    return Ok(Outcome::Retrospect {
                        exit_code: 0,
                        diagnostics: String::new(),
                    });
                }
                self.inner.request(operation).await
            })
        }

        fn attach<'a>(
            &'a self,
            session_id: &'a str,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<
                        Output = Result<
                            crate::broker_client::StreamConnection,
                            crate::broker_client::BrokerError,
                        >,
                    > + Send
                    + 'a,
            >,
        > {
            self.inner.attach(session_id)
        }
    }

    async fn wait_settled(retrospect: &Retrospective) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if !retrospect.status().running {
                return;
            }
            assert!(std::time::Instant::now() < deadline, "run did not settle");
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn a_successful_run_commits_report_and_ledger_cleans_staging_and_revokes_dummy() {
        let (scratch, projects, files) = seed("success");
        let data = scratch.0.join("data");
        let broker = Arc::new(ScriptBroker::new(
            &data,
            "# The title\n\n## Findings\nbody\n",
            &file_row(&files[0]),
        ));
        let retrospect = Retrospective::new(data.clone(), projects, Some(broker.clone()));
        assert!(matches!(
            retrospect.trigger().await,
            TriggerOutcome::Started
        ));
        wait_settled(&retrospect).await;
        let status = retrospect.status();
        assert!(!status.running);
        assert_eq!(status.error, None);
        let reports = retrospect.reports();
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].title, "The title");
        assert!(
            retrospect
                .report(&reports[0].stamp)
                .expect("report")
                .contains("body")
        );
        let ledger = Ledger::load(&data).expect("ledger");
        assert_eq!(ledger.entries.len(), 1);
        assert_eq!(
            ledger.entries.values().next().map(|e| e.status),
            Some(CoverageStatus::Complete)
        );
        assert_eq!(ledger.entries.values().next().map(|e| e.attempts), Some(1));
        assert!(!shared::staging(&data).exists(), "staging was not removed");
        assert!(
            Store::from_data_root(&data)
                .load()
                .expect("store")
                .sessions
                .is_empty(),
            "the dummy key was not revoked"
        );
        // With the only file complete, a second trigger does no work and calls no broker run.
        assert!(matches!(
            retrospect.trigger().await,
            TriggerOutcome::NothingNew
        ));
        assert_eq!(
            broker
                .operations()
                .iter()
                .filter(|op| matches!(op, Operation::RunRetrospect))
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn a_runtime_failure_sets_the_error_commits_nothing_and_next_launch_clears_it() {
        let (scratch, projects, files) = seed("failure");
        let data = scratch.0.join("data");
        let broker = Arc::new(ScriptBroker::new(&data, "# Title\n", "not json"));
        let retrospect = Retrospective::new(data.clone(), projects, Some(broker.clone()));
        assert!(matches!(
            retrospect.trigger().await,
            TriggerOutcome::Started
        ));
        wait_settled(&retrospect).await;
        let status = retrospect.status();
        assert!(!status.running);
        let error = status.error.expect("error set");
        assert!(error.contains("coverage sidecar"), "{error}");
        assert!(retrospect.reports().is_empty());
        assert!(!shared::ledger_path(&data).exists());
        assert!(!shared::staging(&data).exists());
        // NothingNew does not clear the error.
        broker.set("# Second\n", &file_row(&files[0]));
        // First trigger after failure launches (failed ledger never marked), clears error while running, then succeeds.
        assert!(matches!(
            retrospect.trigger().await,
            TriggerOutcome::Started
        ));
        wait_settled(&retrospect).await;
        assert_eq!(retrospect.status().error, None);
        assert_eq!(retrospect.reports().len(), 1);
    }

    #[tokio::test]
    async fn a_symlinked_report_is_refused_and_commits_nothing() {
        let (scratch, projects, files) = seed("report-symlink");
        let data = scratch.0.join("data");
        let secrets_dir = data.join("secrets");
        std::fs::create_dir_all(&secrets_dir).expect("secrets dir");
        let secret = secrets_dir.join("provider-key.txt");
        let secret_contents = "# Title\n\n## Findings\nleaked\n";
        std::fs::write(&secret, secret_contents).expect("secrets-like file");
        let broker = Arc::new(ScriptBroker::new(&data, "# Title\n", &file_row(&files[0])));
        broker.set_symlinks(Some(secret.clone()), None);
        let retrospect = Retrospective::new(data.clone(), projects, Some(broker));
        assert!(matches!(
            retrospect.trigger().await,
            TriggerOutcome::Started
        ));
        wait_settled(&retrospect).await;
        let error = retrospect.status().error.expect("error");
        assert!(error.contains("report"), "{error}");
        assert!(error.contains("not a regular file"), "{error}");
        assert!(retrospect.reports().is_empty());
        assert!(!shared::ledger_path(&data).exists());
        assert_eq!(
            std::fs::read_to_string(&secret).expect("secrets-like file"),
            secret_contents
        );
    }

    #[tokio::test]
    async fn a_symlinked_coverage_sidecar_is_refused_and_commits_nothing() {
        let (scratch, projects, files) = seed("coverage-symlink");
        let data = scratch.0.join("data");
        let secrets_dir = data.join("secrets");
        std::fs::create_dir_all(&secrets_dir).expect("secrets dir");
        let secret = secrets_dir.join("coverage-key.txt");
        let secret_contents = file_row(&files[0]);
        std::fs::write(&secret, &secret_contents).expect("secrets-like file");
        let broker = Arc::new(ScriptBroker::new(
            &data,
            "# Title\n\n## Findings\nbody\n",
            "{}",
        ));
        broker.set_symlinks(None, Some(secret.clone()));
        let retrospect = Retrospective::new(data.clone(), projects, Some(broker));
        assert!(matches!(
            retrospect.trigger().await,
            TriggerOutcome::Started
        ));
        wait_settled(&retrospect).await;
        let error = retrospect.status().error.expect("error");
        assert!(error.contains("coverage sidecar"), "{error}");
        assert!(error.contains("not a regular file"), "{error}");
        assert!(retrospect.reports().is_empty());
        assert!(!shared::ledger_path(&data).exists());
        assert_eq!(
            std::fs::read_to_string(&secret).expect("secrets-like file"),
            secret_contents
        );
    }

    #[tokio::test]
    async fn a_non_zero_exit_uses_the_last_diagnostic_line_and_writes_no_report() {
        let (scratch, projects, _) = seed("exit");
        let data = scratch.0.join("data");
        #[derive(Debug)]
        struct ExitingBroker;
        impl BrokerPort for ExitingBroker {
            fn request<'a>(
                &'a self,
                _operation: Operation,
            ) -> std::pin::Pin<
                Box<
                    dyn std::future::Future<
                            Output = Result<Outcome, crate::broker_client::BrokerError>,
                        > + Send
                        + 'a,
                >,
            > {
                Box::pin(async {
                    Ok(Outcome::Retrospect {
                        exit_code: 7,
                        diagnostics: "line one\nfinal problem\n".to_string(),
                    })
                })
            }
            fn attach<'a>(
                &'a self,
                _session_id: &'a str,
            ) -> std::pin::Pin<
                Box<
                    dyn std::future::Future<
                            Output = Result<
                                crate::broker_client::StreamConnection,
                                crate::broker_client::BrokerError,
                            >,
                        > + Send
                        + 'a,
                >,
            > {
                panic!("attach is not used")
            }
        }
        let retrospect = Retrospective::new(data.clone(), projects, Some(Arc::new(ExitingBroker)));
        assert!(matches!(
            retrospect.trigger().await,
            TriggerOutcome::Started
        ));
        wait_settled(&retrospect).await;
        let error = retrospect.status().error.expect("error");
        assert_eq!(error, "the Retrospective exited with code 7: final problem");
        assert!(!shared::staging(&data).exists());
        assert!(retrospect.reports().is_empty());
    }

    #[tokio::test]
    async fn trigger_refuses_missing_broker_checkout_archive_key_and_corrupt_ledger() {
        let (scratch, projects, _) = seed("preconditions");
        let data = scratch.0.join("data");

        let no_broker = Retrospective::new(data.clone(), projects.clone(), None);
        match no_broker.trigger().await {
            TriggerOutcome::Failed(error) => {
                assert_eq!(error.body.code, crate::http::error::RETROSPECT_UNAVAILABLE);
                assert!(
                    error.body.message.contains("broker"),
                    "{}",
                    error.body.message
                );
            }
            other => panic!("expected failure, got {other:?}"),
        }
        assert!(!no_broker.status().running);

        let broker: Arc<dyn BrokerPort> = Arc::new(crate::broker_client::FakeBroker::new());
        let missing_checkout = Retrospective::new(
            data.clone(),
            scratch.0.join("missing-projects"),
            Some(Arc::clone(&broker)),
        );
        match missing_checkout.trigger().await {
            TriggerOutcome::Failed(error) => assert!(
                error.body.message.contains("Holosmith checkout"),
                "{}",
                error.body.message
            ),
            other => panic!("expected failure, got {other:?}"),
        }

        std::fs::remove_dir_all(shared::corpus_root(&data)).expect("remove archive");
        let missing_archive =
            Retrospective::new(data.clone(), projects.clone(), Some(Arc::clone(&broker)));
        match missing_archive.trigger().await {
            TriggerOutcome::Failed(error) => assert!(
                error.body.message.contains("archived session corpus"),
                "{}",
                error.body.message
            ),
            other => panic!("expected failure, got {other:?}"),
        }
        let transcript =
            data.join("archive/holosmith/20260101T000000Z-0123456789abcdef/transcript");
        std::fs::create_dir_all(&transcript).expect("restore archive");
        std::fs::write(transcript.join("session.jsonl"), "{}\n").expect("transcript");

        Store::from_data_root(&data)
            .remove_provider(shared::PROVIDER)
            .expect("remove key");
        let missing_key =
            Retrospective::new(data.clone(), projects.clone(), Some(Arc::clone(&broker)));
        match missing_key.trigger().await {
            TriggerOutcome::Failed(error) => assert!(
                error.body.message.contains("holosmith key set opencode-go"),
                "{}",
                error.body.message
            ),
            other => panic!("expected failure, got {other:?}"),
        }
        Store::from_data_root(&data)
            .set_provider(shared::PROVIDER, "real-provider-key")
            .expect("restore key");

        let ledger_path = shared::ledger_path(&data);
        std::fs::create_dir_all(ledger_path.parent().expect("parent")).expect("root");
        std::fs::write(&ledger_path, "broken").expect("corrupt ledger");
        let corrupt = Retrospective::new(data.clone(), projects.clone(), Some(Arc::clone(&broker)));
        match corrupt.trigger().await {
            TriggerOutcome::Failed(error) => {
                assert_eq!(error.body.code, crate::http::error::RETROSPECT_UNAVAILABLE);
                assert!(
                    error.body.message.contains("coverage ledger"),
                    "{}",
                    error.body.message
                );
                assert!(
                    error.body.message.contains("repair or remove"),
                    "{}",
                    error.body.message
                );
            }
            other => panic!("expected failure, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn cleanup_at_boot_removes_staging_revokes_dummy_and_asks_cleanup_operation() {
        let (scratch, projects, _) = seed("boot");
        let data = scratch.0.join("data");
        let staging = shared::staging(&data);
        std::fs::create_dir_all(staging.join("out")).expect("staging");
        std::fs::write(staging.join("out/report.md"), "leftover").expect("leftover");
        Store::from_data_root(&data)
            .dummy_for(shared::KEY_ID)
            .expect("dummy");
        let broker = Arc::new(crate::broker_client::FakeBroker::new());
        let retrospect = Retrospective::new(data.clone(), projects, Some(broker.clone()));
        retrospect.cleanup_at_boot().await;
        assert!(!staging.exists());
        assert!(
            Store::from_data_root(&data)
                .load()
                .expect("store")
                .sessions
                .is_empty()
        );
        assert!(
            broker.operations().contains(&Operation::CleanupRetrospect),
            "{:?}",
            broker.operations()
        );
    }

    #[test]
    fn commit_writes_both_files_and_has_no_leftover_temporary_files() {
        let scratch = Scratch::new("commit");
        let data = scratch.0.join("data");
        commit(&data, "20260101T000000Z", "# Report\n", "{}\n").expect("commit");
        assert_eq!(
            std::fs::read_to_string(shared::report_path(&data, "20260101T000000Z"))
                .expect("report"),
            "# Report\n"
        );
        assert_eq!(
            std::fs::read_to_string(shared::ledger_path(&data)).expect("ledger"),
            "{}\n"
        );
        let leftovers: Vec<String> = std::fs::read_dir(shared::root(&data))
            .expect("root")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn the_ledger_json_contains_only_the_expected_fields() {
        let mut ledger = Ledger::default();
        let file = ArchiveFile {
            archive: "a".to_string(),
            file: "f.jsonl".to_string(),
            sha256: "s".to_string(),
            host_path: std::path::PathBuf::from("/tmp/f"),
            container_path: "/archive/holosmith/a/transcript/f.jsonl".to_string(),
            bytes: 1,
        };
        ledger
            .apply(
                &CoverageSidecar {
                    files: vec![crate::retrospect::ledger::CoverageSidecarEntry {
                        archive: "a".to_string(),
                        file: "f.jsonl".to_string(),
                        sha256: "s".to_string(),
                        status: CoverageStatus::Complete,
                    }],
                },
                &[file],
                "20260101T000000Z",
            )
            .expect("apply");
        let parsed: serde_json::Value =
            serde_json::from_str(&ledger.to_json()).expect("ledger json");
        assert_eq!(parsed["version"], 1);
        let mut keys: Vec<&str> = parsed["files"][0]
            .as_object()
            .expect("entry")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["archive", "attempts", "file", "report", "sha256", "status"]
        );
        let _ = BTreeMap::<(), ()>::new();
    }
}
