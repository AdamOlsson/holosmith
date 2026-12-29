//! Retrospective integration through the controller module: archive selection, staging, commit, retention,
//! boot cleanup and immediate refusals.

use std::sync::Arc;
use std::time::{Duration, Instant};

use holosmith_controller::http::error::RETROSPECT_UNAVAILABLE;
use holosmith_controller::key::Store;
use holosmith_controller::retrospect::{CoverageStatus, Ledger, Retrospective, TriggerOutcome};
use holosmith_core::retrospect as shared;

mod support;
use support::{ScriptBroker, ScriptPlan, TempDir};

struct Fixture {
    _dir: TempDir,
    data: std::path::PathBuf,
    projects: std::path::PathBuf,
    broker: Arc<ScriptBroker>,
}

impl Fixture {
    fn new(label: &str) -> Self {
        let dir = TempDir::new(&format!("retrospect-{label}"));
        let data = dir.path().join("data");
        let projects = dir.path().join("projects");
        std::fs::create_dir_all(projects.join("holosmith")).expect("checkout");
        std::fs::create_dir_all(data.join("archive/holosmith")).expect("archive");
        std::fs::create_dir_all(data.join("secrets")).expect("secrets");
        let broker = Arc::new(ScriptBroker::new(data.clone()));
        let fixture = Self {
            _dir: dir,
            data,
            projects,
            broker,
        };
        Store::from_data_root(&fixture.data)
            .set_provider(shared::PROVIDER, "real-provider-key")
            .expect("provider key");
        fixture
    }

    fn add_session(&self, archive: &str, file: &str, body: &str) {
        let transcript = self
            .data
            .join("archive/holosmith")
            .join(archive)
            .join("transcript");
        std::fs::create_dir_all(&transcript).expect("transcript dir");
        std::fs::write(transcript.join(file), body).expect("transcript");
    }

    fn retrospect(&self) -> Retrospective {
        Retrospective::new(
            self.data.clone(),
            self.projects.clone(),
            Some(self.broker.clone()),
        )
    }

    fn plan_complete(&self, report: &str) -> Vec<String> {
        let files = holosmith_controller::retrospect::scan::scan(&self.data).expect("scan");
        let ledger = Ledger::load(&self.data).expect("ledger");
        let selection = ledger.select(&files);
        let stamps: Vec<String> = selection
            .selected
            .iter()
            .map(|file| {
                format!(
                    "{{\"archive\":\"{}\",\"file\":\"{}\",\"sha256\":\"{}\",\"status\":\"complete\"}}",
                    file.archive, file.file, file.sha256
                )
            })
            .collect();
        self.broker.set_plan(ScriptPlan {
            exit_code: 0,
            diagnostics: String::new(),
            report: Some(report.to_string()),
            coverage: Some(format!("{{\"files\":[{}]}}", stamps.join(","))),
        });
        selection
            .selected
            .iter()
            .map(|file| file.container_path.clone())
            .collect()
    }
}

const TRANSCRIPT: &str = concat!(
    "{\"type\":\"session\",\"version\":3,\"timestamp\":\"2026-01-01T00:00:00Z\"}\n",
    "{\"type\":\"message\",\"timestamp\":\"2026-01-01T00:00:01Z\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"hi\"}],\"usage\":{\"input\":10,\"output\":2,\"totalTokens\":12},\"durationMs\":500}}\n"
);

async fn settle(retrospect: &Retrospective) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while retrospect.status().running {
        assert!(Instant::now() < deadline, "Retrospective did not settle");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_run_commits_report_and_ledger_then_the_next_run_is_incremental_and_reads_prior_reports()
{
    let fixture = Fixture::new("incremental");
    fixture.add_session(
        "20260101T000000Z-0123456789abcdef",
        "session.jsonl",
        TRANSCRIPT,
    );
    fixture.add_session(
        "20260102T000000Z-fedcba9876543210",
        "child.jsonl",
        TRANSCRIPT,
    );
    let paths = fixture.plan_complete("# First Retrospective\n\n## Findings\nfirst body\n");
    assert_eq!(paths.len(), 2);
    let retrospect = fixture.retrospect();

    assert!(matches!(
        retrospect.trigger().await,
        TriggerOutcome::Started
    ));
    settle(&retrospect).await;
    let status = retrospect.status();
    assert!(!status.running);
    assert_eq!(status.error, None);
    let reports = retrospect.reports();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].title, "First Retrospective");
    let first_stamp = reports[0].stamp.clone();
    assert!(
        retrospect
            .report(&first_stamp)
            .expect("report")
            .contains("first body")
    );
    let ledger = Ledger::load(&fixture.data).expect("ledger");
    assert_eq!(ledger.entries.len(), 2);
    assert!(
        ledger
            .entries
            .values()
            .all(|entry| entry.status == CoverageStatus::Complete && entry.attempts == 1)
    );
    assert!(!shared::staging(&fixture.data).exists());
    assert!(
        Store::from_data_root(&fixture.data)
            .load()
            .expect("store")
            .sessions
            .is_empty(),
        "dummy key was not revoked"
    );

    // Staging observed by the broker during the first run: prompt, dummy-backed models, fixed settings.
    let view = fixture.broker.view().expect("staging view");
    assert!(view.staging_exists);
    let prompt = view.prompt.expect("PROMPT.md");
    for path in &paths {
        assert!(prompt.contains(path), "prompt lacks {path}");
    }
    assert!(
        prompt.contains("| File | Turns |"),
        "prompt lacks metrics table"
    );
    assert!(prompt.contains("opencode-go/deepseek-v4.1-flash"));
    assert!(prompt.contains("high"));
    assert!(
        view.report_copies.is_empty(),
        "first run has no prior reports"
    );
    let models: serde_json::Value =
        serde_json::from_str(view.models.as_deref().expect("models.json")).expect("models json");
    let dummy = models["providers"]["opencode-go"]["apiKey"]
        .as_str()
        .expect("dummy apiKey");
    assert!(dummy.starts_with("hs-dummy-"), "{dummy}");
    assert!(
        !view
            .models
            .as_deref()
            .expect("models.json")
            .contains("real-provider-key")
    );
    let settings: serde_json::Value =
        serde_json::from_str(view.settings.as_deref().expect("settings.json"))
            .expect("settings json");
    assert_eq!(settings["defaultProvider"], "opencode-go");
    assert_eq!(settings["defaultModel"], "deepseek-v4.1-flash");
    assert_eq!(settings["defaultThinkingLevel"], "high");

    // Nothing new: no staging, no run, no error change.
    assert!(matches!(
        retrospect.trigger().await,
        TriggerOutcome::NothingNew
    ));
    assert_eq!(fixture.broker.run_calls(), 1);

    // A new archive file launches only that file and snapshots the prior current report for recurrence.
    fixture.add_session(
        "20260103T000000Z-1111222233334444",
        "session.jsonl",
        TRANSCRIPT,
    );
    let new_paths = fixture.plan_complete("# Second Retrospective\n\nsecond body\n");
    assert_eq!(new_paths.len(), 1);
    assert!(matches!(
        retrospect.trigger().await,
        TriggerOutcome::Started
    ));
    settle(&retrospect).await;
    assert_eq!(fixture.broker.run_calls(), 2);
    assert_eq!(retrospect.status().error, None);
    let reports = retrospect.reports();
    assert_eq!(reports.len(), 2);
    assert_eq!(reports[0].title, "Second Retrospective");
    assert_eq!(reports[1].stamp, first_stamp);
    let view = fixture.broker.view().expect("second staging view");
    assert_eq!(
        view.report_copies,
        vec![format!("{first_stamp}.md")],
        "the snapshot holds only the current prior report"
    );
    let prompt = view.prompt.expect("second prompt");
    assert!(prompt.contains(&first_stamp), "{prompt}");
    assert!(prompt.contains("First Retrospective"), "{prompt}");
    assert!(prompt.contains(&new_paths[0]), "{prompt}");
    let ledger = Ledger::load(&fixture.data).expect("ledger");
    assert_eq!(ledger.entries.len(), 3);
}

#[tokio::test]
async fn a_failed_run_commits_nothing_removes_staging_revokes_dummy_and_the_next_launch_clears_error()
 {
    let fixture = Fixture::new("failure");
    fixture.add_session(
        "20260101T000000Z-0123456789abcdef",
        "session.jsonl",
        TRANSCRIPT,
    );
    fixture.broker.set_plan(ScriptPlan {
        exit_code: 0,
        diagnostics: String::new(),
        report: Some("# Should not commit\n".to_string()),
        coverage: Some("not json".to_string()),
    });
    let retrospect = fixture.retrospect();
    assert!(matches!(
        retrospect.trigger().await,
        TriggerOutcome::Started
    ));
    settle(&retrospect).await;
    let error = retrospect.status().error.expect("runtime error");
    assert!(error.contains("coverage sidecar"), "{error}");
    assert!(retrospect.reports().is_empty());
    assert!(!shared::ledger_path(&fixture.data).exists());
    assert!(!shared::staging(&fixture.data).exists());
    assert!(
        Store::from_data_root(&fixture.data)
            .load()
            .expect("store")
            .sessions
            .is_empty()
    );

    // The failed file was never marked, so a new trigger launches again and clears the error on success.
    fixture.plan_complete("# Recovered\n\nbody\n");
    assert!(matches!(
        retrospect.trigger().await,
        TriggerOutcome::Started
    ));
    settle(&retrospect).await;
    assert_eq!(retrospect.status().error, None);
    assert_eq!(retrospect.reports().len(), 1);
    assert_eq!(fixture.broker.run_calls(), 2);
}

#[tokio::test]
async fn a_non_zero_exit_sets_the_last_diagnostic_sentence_and_commits_nothing() {
    let fixture = Fixture::new("exit");
    fixture.add_session(
        "20260101T000000Z-0123456789abcdef",
        "session.jsonl",
        TRANSCRIPT,
    );
    fixture.broker.set_plan(ScriptPlan {
        exit_code: 4,
        diagnostics: "line one\nlast real line\n".to_string(),
        report: Some("# Nope\n".to_string()),
        coverage: Some("{\"files\":[]}".to_string()),
    });
    let retrospect = fixture.retrospect();
    assert!(matches!(
        retrospect.trigger().await,
        TriggerOutcome::Started
    ));
    settle(&retrospect).await;
    assert_eq!(
        retrospect.status().error.as_deref(),
        Some("the Retrospective exited with code 4: last real line")
    );
    assert!(retrospect.reports().is_empty());
    assert!(!shared::ledger_path(&fixture.data).exists());
}

#[tokio::test]
async fn boot_cleanup_removes_staging_revokes_dummy_calls_broker_and_keeps_reports_and_ledger() {
    let fixture = Fixture::new("boot");
    std::fs::create_dir_all(shared::root(&fixture.data)).expect("root");
    std::fs::write(
        shared::report_path(&fixture.data, "20260101T000000Z"),
        "# Kept\n",
    )
    .expect("report");
    std::fs::write(
        shared::ledger_path(&fixture.data),
        "{\"version\":1,\"files\":[]}\n",
    )
    .expect("ledger");
    let staging = shared::staging(&fixture.data);
    std::fs::create_dir_all(staging.join("out")).expect("staging");
    std::fs::write(staging.join("out/report.md"), "leftover").expect("leftover");
    Store::from_data_root(&fixture.data)
        .dummy_for(shared::KEY_ID)
        .expect("dummy");
    let retrospect = fixture.retrospect();
    retrospect.cleanup_at_boot().await;
    assert!(!staging.exists());
    assert!(
        Store::from_data_root(&fixture.data)
            .load()
            .expect("store")
            .sessions
            .is_empty()
    );
    assert!(
        fixture
            .broker
            .operations()
            .contains(&holosmith_core::broker_protocol::Operation::CleanupRetrospect)
    );
    assert_eq!(
        std::fs::read_to_string(shared::report_path(&fixture.data, "20260101T000000Z"))
            .expect("report"),
        "# Kept\n"
    );
    assert_eq!(
        std::fs::read_to_string(shared::ledger_path(&fixture.data)).expect("ledger"),
        "{\"version\":1,\"files\":[]}\n"
    );
    assert_eq!(retrospect.status().error, None);
    assert!(!retrospect.status().running);
}

#[tokio::test]
async fn missing_provider_key_ledger_corruption_checkout_or_archive_are_immediate_refusals() {
    let fixture = Fixture::new("refusals");
    fixture.add_session(
        "20260101T000000Z-0123456789abcdef",
        "session.jsonl",
        TRANSCRIPT,
    );
    fixture.plan_complete("# Report\n");

    Store::from_data_root(&fixture.data)
        .remove_provider(shared::PROVIDER)
        .expect("remove key");
    let retrospect = fixture.retrospect();
    match retrospect.trigger().await {
        TriggerOutcome::Failed(error) => {
            assert_eq!(error.body.code, RETROSPECT_UNAVAILABLE);
            assert!(
                error.body.message.contains("holosmith key set opencode-go"),
                "{}",
                error.body.message
            );
        }
        other => panic!("expected refusal, got {other:?}"),
    }
    assert!(!retrospect.status().running);
    assert_eq!(fixture.broker.run_calls(), 0);
    Store::from_data_root(&fixture.data)
        .set_provider(shared::PROVIDER, "real-provider-key")
        .expect("restore key");

    std::fs::create_dir_all(shared::root(&fixture.data)).expect("root");
    std::fs::write(shared::ledger_path(&fixture.data), "broken").expect("corrupt");
    match retrospect.trigger().await {
        TriggerOutcome::Failed(error) => {
            assert_eq!(error.body.code, RETROSPECT_UNAVAILABLE);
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
        other => panic!("expected refusal, got {other:?}"),
    }
    std::fs::remove_file(shared::ledger_path(&fixture.data)).expect("remove corrupt");

    std::fs::remove_dir(fixture.projects.join("holosmith")).expect("remove checkout");
    match retrospect.trigger().await {
        TriggerOutcome::Failed(error) => {
            assert_eq!(error.body.code, RETROSPECT_UNAVAILABLE);
            assert!(
                error.body.message.contains("checkout"),
                "{}",
                error.body.message
            );
        }
        other => panic!("expected refusal, got {other:?}"),
    }
    std::fs::create_dir_all(fixture.projects.join("holosmith")).expect("restore checkout");

    std::fs::remove_dir_all(shared::corpus_root(&fixture.data)).expect("remove archive");
    match retrospect.trigger().await {
        TriggerOutcome::Failed(error) => {
            assert_eq!(error.body.code, RETROSPECT_UNAVAILABLE);
            assert!(
                error.body.message.contains("archived session corpus"),
                "{}",
                error.body.message
            );
        }
        other => panic!("expected refusal, got {other:?}"),
    }
    std::fs::create_dir_all(shared::corpus_root(&fixture.data)).expect("restore archive");
    assert_eq!(fixture.broker.run_calls(), 0);
}

#[tokio::test]
async fn a_retrospective_without_a_broker_is_refused_and_leaves_no_run_state() {
    let fixture = Fixture::new("no-broker");
    fixture.add_session(
        "20260101T000000Z-0123456789abcdef",
        "session.jsonl",
        TRANSCRIPT,
    );
    let retrospect = Retrospective::new(fixture.data.clone(), fixture.projects.clone(), None);
    match retrospect.trigger().await {
        TriggerOutcome::Failed(error) => {
            assert_eq!(error.body.code, RETROSPECT_UNAVAILABLE);
            assert!(
                error.body.message.contains("broker"),
                "{}",
                error.body.message
            );
        }
        other => panic!("expected refusal, got {other:?}"),
    }
    assert!(!retrospect.status().running);
}

#[tokio::test]
async fn an_eleventh_report_moves_the_oldest_to_the_archive_and_keeps_ten_current() {
    let fixture = Fixture::new("retention");
    fixture.add_session(
        "20260101T000000Z-0123456789abcdef",
        "session.jsonl",
        TRANSCRIPT,
    );
    let root = shared::root(&fixture.data);
    std::fs::create_dir_all(&root).expect("root");
    let oldest = "20200101T000000Z";
    let mut stamps = vec![oldest.to_string()];
    std::fs::write(shared::report_path(&fixture.data, oldest), "# Oldest\n").expect("oldest");
    for day in 2..=10 {
        let stamp = format!("202001{day:02}T000000Z");
        std::fs::write(
            shared::report_path(&fixture.data, &stamp),
            format!("# Report {day}\n"),
        )
        .expect("report");
        stamps.push(stamp);
    }
    fixture.plan_complete("# Newest\n");
    let retrospect = fixture.retrospect();
    assert!(matches!(
        retrospect.trigger().await,
        TriggerOutcome::Started
    ));
    settle(&retrospect).await;
    assert_eq!(retrospect.status().error, None);
    let current = retrospect.reports();
    assert_eq!(current.len(), 10);
    assert!(current.iter().all(|report| report.stamp != oldest));
    assert!(
        shared::archived_report_path(&fixture.data, oldest).exists(),
        "oldest report was not archived"
    );
    assert!(matches!(
        retrospect.report(oldest),
        Err(holosmith_controller::retrospect::ReportError::NotFound)
    ));
    assert_eq!(stamps.len(), 10);
}

#[tokio::test]
async fn host_resources_and_the_append_reach_a_retrospective_run() {
    let fixture = Fixture::new("host-resources");
    fixture.add_session(
        "20260101T000000Z-0123456789abcdef",
        "session.jsonl",
        TRANSCRIPT,
    );
    let _ = fixture.plan_complete("# Title\n\n## Findings\nbody\n");
    let gate = fixture.broker.pause_run();
    let agent = holosmith_core::config::Agent {
        skill_dirs: vec![std::path::PathBuf::from("/host/skills")],
        prompt_dirs: vec![std::path::PathBuf::from("/host/prompts")],
        ..holosmith_core::config::Agent::default()
    };
    let retrospect = fixture.retrospect().with_agent(agent.clone());
    assert!(matches!(
        retrospect.trigger().await,
        TriggerOutcome::Started
    ));
    let deadline = Instant::now() + Duration::from_secs(5);
    while fixture.broker.view().is_none() {
        assert!(
            Instant::now() < deadline,
            "the run never reached the broker"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let pi_home = shared::pi_home(&fixture.data);
    assert!(pi_home.join("resources/skills/0").is_dir());
    assert!(pi_home.join("resources/prompts/0").is_dir());
    assert_eq!(
        std::fs::read_to_string(pi_home.join("APPEND_SYSTEM.md")).expect("APPEND_SYSTEM.md"),
        holosmith_controller::agent::APPEND_SYSTEM
    );
    assert_eq!(
        std::fs::read_to_string(
            pi_home.join(holosmith_controller::retrospect::run::REVIEWER_AGENT_FILE)
        )
        .expect("reviewer agent"),
        holosmith_controller::retrospect::run::REVIEWER_AGENT
    );
    assert_eq!(
        std::fs::read_to_string(
            pi_home.join(holosmith_controller::retrospect::run::SLICE_EXTENSION_FILE)
        )
        .expect("slice extension"),
        holosmith_controller::retrospect::run::SLICE_EXTENSION
    );
    assert_eq!(
        std::fs::read_to_string(pi_home.join("extensions/subagent/config.json"))
            .expect("delegation config"),
        holosmith_controller::agent::subagent_config(&agent)
    );
    assert!(
        !pi_home.join("AGENTS.md").exists(),
        "a Retrospective run must not get the session environment instructions"
    );
    gate.notify_one();
    settle(&retrospect).await;
    assert_eq!(retrospect.status().error, None);
}

/// The extension staged for `retrospective-reviewer` must expose a tool that reads a >50 KB JSONL record
/// completely, even when the output has to be sliced across several calls. Node is present in every image this
/// tree runs tests in; a host without node skips the execution check locally.
#[test]
fn the_staged_slice_tool_reads_a_large_jsonl_record_completely() {
    let agent = holosmith_controller::retrospect::run::REVIEWER_AGENT;
    assert!(agent.contains("name: retrospective-reviewer"), "{agent}");
    assert!(agent.contains("read_jsonl_record"), "{agent}");
    assert!(agent.contains("bash"), "{agent}");
    assert!(
        agent.contains("subagentOnlyExtensions: ../extensions/retrospect-slice/index.js"),
        "{agent}"
    );

    let dir = TempDir::new("retrospect-slice-tool");
    let extension = dir.file("index.js");
    std::fs::write(
        &extension,
        holosmith_controller::retrospect::run::SLICE_EXTENSION,
    )
    .expect("extension");
    let record = format!(
        "{{\"type\":\"message\",\"payload\":\"{}{}\"}}",
        "a".repeat(80 * 1024),
        "tail-é"
    );
    let jsonl = dir.file("session.jsonl");
    std::fs::write(
        &jsonl,
        format!("{{\"type\":\"session\"}}\n{record}\n{{\"type\":\"message\"}}\n"),
    )
    .expect("jsonl");

    let script = r#"
import { pathToFileURL } from "node:url";
const [extension, file] = process.argv.slice(1);
const mod = await import(pathToFileURL(extension).href);
let tool;
mod.default({ registerTool(definition) { tool = definition; } });
let offset = 0;
let assembled = "";
let complete = false;
let calls = 0;
while (!complete) {
  const result = await tool.execute("id", { path: file, record: 2, offset, limit: 20000 }, null, null, { cwd: process.cwd() });
  const text = result.content[0].text;
  const marker = text.indexOf("\n");
  const footer = text.indexOf("\n\n[record ");
  const body = text.slice(marker + 1, footer < 0 ? text.length : footer);
  assembled += body;
  offset = result.details.next_offset;
  complete = result.details.complete;
  calls += 1;
  if (calls > 20) throw new Error("did not complete");
}
process.stdout.write(JSON.stringify({ assembled, calls }));
"#;
    let output = match std::process::Command::new("node")
        .arg("--input-type=module")
        .arg("-e")
        .arg(script)
        .arg(&extension)
        .arg(&jsonl)
        .output()
    {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => panic!("node could not be started: {error}"),
    };
    assert!(
        output.status.success(),
        "node tool check failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let parsed: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("tool check output");
    assert!(parsed["calls"].as_u64().unwrap_or(0) > 1, "{parsed}");
    assert_eq!(parsed["assembled"].as_str(), Some(record.as_str()));
}

#[tokio::test]
async fn flattened_subagent_transcripts_produce_nonzero_metrics_in_the_prompt() {
    let fixture = Fixture::new("flattened");
    fixture.add_session(
        "20260101T000000Z-aaaaaaaaaaaaaaaa",
        "worker-transcript.jsonl",
        include_str!("fixtures/retrospect/worker-transcript.jsonl"),
    );
    fixture.add_session(
        "20260101T000001Z-bbbbbbbbbbbbbbbb",
        "reviewer-transcript.jsonl",
        include_str!("fixtures/retrospect/reviewer-transcript.jsonl"),
    );
    let paths = fixture.plan_complete("# Flattened\n\nbody\n");
    assert_eq!(paths.len(), 2);
    let retrospect = fixture.retrospect();
    assert!(matches!(
        retrospect.trigger().await,
        TriggerOutcome::Started
    ));
    settle(&retrospect).await;
    assert_eq!(retrospect.status().error, None);
    let prompt = fixture
        .broker
        .view()
        .expect("staging view")
        .prompt
        .expect("PROMPT.md");
    assert!(
        prompt.contains("/worker-transcript.jsonl | 2 | 200 | 70 | 780/20 | 20 | 1070 | 0.0079 |"),
        "{prompt}"
    );
    assert!(
        prompt
            .contains("/reviewer-transcript.jsonl | 2 | 250 | 70 | 1070/10 | 19 | 1400 | 0.0105 |"),
        "{prompt}"
    );
    assert!(prompt.contains("1 (read 1)"), "{prompt}");
    assert!(prompt.contains("2 (bash 1, read 1)"), "{prompt}");
}
