//! Retrospective HTTP surface: manifest kinds, guards, status JSON, trigger outcomes, report markdown and 404s.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::Method;
use holosmith_controller::config::Config;
use holosmith_controller::http::error::{
    BAD_CLIENT, BAD_HOST, BAD_ORIGIN, DRAINING, NOT_FOUND, RETROSPECT_RUNNING,
    RETROSPECT_UNAVAILABLE,
};
use holosmith_controller::http::{self, App, Guards, RouteKind};
use holosmith_controller::key::Store;
use holosmith_controller::retrospect::{Ledger, Retrospective};
use holosmith_core::retrospect as shared;

mod support;
use support::{
    Response, ScriptBroker, ScriptPlan, Served, TempDir, fetch, request, retrospective_state,
};

const ORIGIN: &str = "http://localhost:8080";
const LOOPBACK: &str = "127.0.0.1";

const MUTATING_HEADERS: &[(&str, &str)] = &[
    ("Host", LOOPBACK),
    ("Origin", ORIGIN),
    ("Content-Type", "application/json"),
    ("X-Holosmith-Client", "1"),
];

const TRANSCRIPT: &str = concat!(
    "{\"type\":\"session\",\"version\":3,\"timestamp\":\"2026-01-01T00:00:00Z\"}\n",
    "{\"type\":\"message\",\"timestamp\":\"2026-01-01T00:00:01Z\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"hi\"}],\"usage\":{\"input\":10,\"output\":2,\"totalTokens\":12},\"durationMs\":500}}\n"
);

struct Fixture {
    _dir: TempDir,
    data: std::path::PathBuf,
    projects: std::path::PathBuf,
    broker: Arc<ScriptBroker>,
}

impl Fixture {
    fn new(label: &str) -> Self {
        let dir = TempDir::new(&format!("retrospect-api-{label}"));
        let data = dir.path().join("data");
        let projects = dir.path().join("projects");
        std::fs::create_dir_all(projects.join("holosmith")).expect("checkout");
        std::fs::create_dir_all(data.join("archive/holosmith")).expect("archive");
        std::fs::create_dir_all(data.join("secrets")).expect("secrets");
        Store::from_data_root(&data)
            .set_provider(shared::PROVIDER, "real-provider-key")
            .expect("provider key");
        let broker = Arc::new(ScriptBroker::new(data.clone()));
        Self {
            _dir: dir,
            data,
            projects,
            broker,
        }
    }

    fn config(&self) -> Config {
        Config {
            data_root: self.data.clone(),
            projects_root: self.projects.clone(),
            base_image: "holosmith-base:test".to_string(),
            ..Config::default()
        }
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

    async fn start(&self, retrospect: Retrospective) -> Served {
        let state = retrospective_state(&self._dir, self.config(), retrospect);
        Served::start_with(
            http::router(state),
            Guards::from_config(&self.config()),
            Duration::from_secs(10),
        )
        .await
    }

    fn complete_plan(&self, report: &str) {
        let files = holosmith_controller::retrospect::scan::scan(&self.data).expect("scan");
        let ledger = Ledger::load(&self.data).expect("ledger");
        let selected = ledger.select(&files);
        let entries: Vec<String> = selected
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
            coverage: Some(format!("{{\"files\":[{}]}}", entries.join(","))),
        });
    }
}

async fn post_retrospect(addr: std::net::SocketAddr, headers: &[(&str, &str)]) -> Response {
    let mut text = String::from("POST /api/retrospect HTTP/1.1\r\n");
    for (name, value) in headers {
        text.push_str(&format!("{name}: {value}\r\n"));
    }
    text.push_str("Content-Length: 0\r\nConnection: close\r\n\r\n");
    request(addr, &text).await
}

fn body_json(response: &Response) -> serde_json::Value {
    serde_json::from_str(&response.body).expect("JSON body")
}

async fn settled(retrospect: &Retrospective) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while retrospect.status().running {
        assert!(Instant::now() < deadline, "run did not settle");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn state_for_manifest(fixture: &Fixture, retrospect: Retrospective) -> http::AppState {
    retrospective_state(&fixture._dir, fixture.config(), retrospect)
}

#[test]
fn the_manifest_records_the_retrospect_reads_and_mutating_trigger() {
    let fixture = Fixture::new("manifest");
    let retrospect = Retrospective::new(
        fixture.data.clone(),
        fixture.projects.clone(),
        Some(fixture.broker.clone()),
    );
    let app = App::new(
        http::router(state_for_manifest(&fixture, retrospect)),
        Guards::from_config(&fixture.config()),
    );
    let routes: Vec<(String, Method, RouteKind)> = app
        .manifest()
        .iter()
        .filter(|entry| entry.path.starts_with("/api/retrospect"))
        .map(|entry| (entry.path.clone(), entry.method.clone(), entry.kind))
        .collect();
    assert_eq!(
        routes,
        [
            (
                "/api/retrospect".to_string(),
                Method::GET,
                RouteKind::ReadOnly
            ),
            (
                "/api/retrospect".to_string(),
                Method::POST,
                RouteKind::Mutating
            ),
            (
                "/api/retrospect/reports/{stamp}".to_string(),
                Method::GET,
                RouteKind::ReadOnly
            ),
        ]
    );
}

#[tokio::test]
async fn the_trigger_is_refused_without_the_mutation_headers() {
    let fixture = Fixture::new("guards");
    let retrospect = Retrospective::new(
        fixture.data.clone(),
        fixture.projects.clone(),
        Some(fixture.broker.clone()),
    );
    let served = fixture.start(retrospect).await;

    let missing_origin =
        post_retrospect(served.addr, &[("Host", LOOPBACK), ("Content-Length", "0")]).await;
    assert_eq!(missing_origin.status, 403);
    assert_eq!(body_json(&missing_origin)["code"], BAD_ORIGIN);

    let missing_client = post_retrospect(
        served.addr,
        &[
            ("Host", LOOPBACK),
            ("Origin", ORIGIN),
            ("Content-Type", "application/json"),
        ],
    )
    .await;
    assert_eq!(missing_client.status, 403);
    assert_eq!(body_json(&missing_client)["code"], BAD_CLIENT);

    let bad_host = [
        ("Host", "evil.example"),
        ("Origin", ORIGIN),
        ("Content-Type", "application/json"),
        ("X-Holosmith-Client", "1"),
    ];
    let response = post_retrospect(served.addr, &bad_host).await;
    assert_eq!(response.status, 403);
    assert_eq!(body_json(&response)["code"], BAD_HOST);
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn the_status_route_answers_running_error_and_the_newest_ten_current_reports() {
    let fixture = Fixture::new("status");
    let retrospect = Retrospective::new(
        fixture.data.clone(),
        fixture.projects.clone(),
        Some(fixture.broker.clone()),
    );
    let served = fixture.start(retrospect).await;
    // At most ten current reports, newest first; archived and non-stamp files are excluded.
    let root = shared::root(&fixture.data);
    std::fs::create_dir_all(&root).expect("root");
    for day in 1..=11 {
        let stamp = format!("202601{day:02}T000000Z");
        std::fs::write(
            shared::report_path(&fixture.data, &stamp),
            format!("# Report {day}\nbody\n"),
        )
        .expect("report");
    }
    std::fs::create_dir_all(shared::reports_archive(&fixture.data)).expect("archive");
    std::fs::write(
        shared::archived_report_path(&fixture.data, "20250101T000000Z"),
        "# Archived\n",
    )
    .expect("archived");
    std::fs::write(root.join("notes.md"), "# Not a stamp\n").expect("notes");
    std::fs::write(shared::ledger_path(&fixture.data), "broken").expect("ledger");

    let response = fetch(served.addr, "/api/retrospect").await;
    assert_eq!(response.status, 200);
    assert_eq!(response.header("content-type"), Some("application/json"));
    let body = body_json(&response);
    assert_eq!(body["running"], false);
    assert!(body["error"].is_null());
    let reports = body["reports"].as_array().expect("reports array");
    assert_eq!(reports.len(), 10);
    assert_eq!(reports[0]["stamp"], "20260111T000000Z");
    assert_eq!(reports[0]["title"], "Report 11");
    assert_eq!(reports[9]["stamp"], "20260102T000000Z");
    assert_eq!(reports[9]["title"], "Report 2");
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn trigger_answers_200_nothing_new_and_202_started() {
    let fixture = Fixture::new("trigger");
    let retrospect = Retrospective::new(
        fixture.data.clone(),
        fixture.projects.clone(),
        Some(fixture.broker.clone()),
    );
    let served = fixture.start(retrospect.clone()).await;

    let nothing = post_retrospect(served.addr, MUTATING_HEADERS).await;
    assert_eq!(nothing.status, 200, "{}", nothing.body);
    assert_eq!(
        body_json(&nothing),
        serde_json::json!({"started": false, "reason": "nothing_new"})
    );

    fixture.add_session(
        "20260101T000000Z-0123456789abcdef",
        "session.jsonl",
        TRANSCRIPT,
    );
    fixture.complete_plan("# API Report\n\nbody\n");
    let started = post_retrospect(served.addr, MUTATING_HEADERS).await;
    assert_eq!(started.status, 202, "{}", started.body);
    assert_eq!(body_json(&started), serde_json::json!({"started": true}));
    settled(&retrospect).await;
    let status = body_json(&fetch(served.addr, "/api/retrospect").await);
    assert_eq!(status["running"], false);
    assert!(status["error"].is_null());
    assert_eq!(status["reports"][0]["title"], "API Report");
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn a_second_trigger_while_running_is_409_retrospect_running() {
    let fixture = Fixture::new("running");
    fixture.add_session(
        "20260101T000000Z-0123456789abcdef",
        "session.jsonl",
        TRANSCRIPT,
    );
    fixture.complete_plan("# Slow\n");
    let gate = fixture.broker.pause_run();
    let retrospect = Retrospective::new(
        fixture.data.clone(),
        fixture.projects.clone(),
        Some(fixture.broker.clone()),
    );
    let served = fixture.start(retrospect.clone()).await;

    let first = post_retrospect(served.addr, MUTATING_HEADERS).await;
    assert_eq!(first.status, 202, "{}", first.body);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !retrospect.status().running {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // The first request's background task may not yet have entered `RunRetrospect`; the status flag is already
    // true, which is what the second trigger checks.
    let second = post_retrospect(served.addr, MUTATING_HEADERS).await;
    assert_eq!(second.status, 409, "{}", second.body);
    let body = body_json(&second);
    assert_eq!(body["code"], RETROSPECT_RUNNING);
    assert!(
        body["message"]
            .as_str()
            .expect("message")
            .contains("already running")
    );

    gate.notify_one();
    settled(&retrospect).await;
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn precondition_failures_answer_409_retrospect_unavailable() {
    let fixture = Fixture::new("unavailable");
    let retrospect = Retrospective::new(fixture.data.clone(), fixture.projects.clone(), None);
    let served = fixture.start(retrospect).await;
    let response = post_retrospect(served.addr, MUTATING_HEADERS).await;
    assert_eq!(response.status, 409, "{}", response.body);
    let body = body_json(&response);
    assert_eq!(body["code"], RETROSPECT_UNAVAILABLE);
    assert!(
        body["message"]
            .as_str()
            .expect("message")
            .contains("broker")
    );
    served.finish().await.expect("clean shutdown");

    let fixture = Fixture::new("unavailable-ledger");
    let retrospect = Retrospective::new(
        fixture.data.clone(),
        fixture.projects.clone(),
        Some(fixture.broker.clone()),
    );
    fixture.add_session(
        "20260101T000000Z-0123456789abcdef",
        "session.jsonl",
        TRANSCRIPT,
    );
    std::fs::create_dir_all(shared::root(&fixture.data)).expect("root");
    std::fs::write(shared::ledger_path(&fixture.data), "broken").expect("corrupt");
    let served = fixture.start(retrospect).await;
    let response = post_retrospect(served.addr, MUTATING_HEADERS).await;
    assert_eq!(response.status, 409, "{}", response.body);
    let body = body_json(&response);
    assert_eq!(body["code"], RETROSPECT_UNAVAILABLE);
    assert!(
        body["message"]
            .as_str()
            .expect("message")
            .contains("repair or remove")
    );
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn the_report_route_serves_markdown_and_404s_absent_invalid_or_archived_stamps() {
    let fixture = Fixture::new("report");
    let retrospect = Retrospective::new(
        fixture.data.clone(),
        fixture.projects.clone(),
        Some(fixture.broker.clone()),
    );
    let stamp = "20260102T030405Z";
    std::fs::create_dir_all(shared::root(&fixture.data)).expect("root");
    let markdown = "# A Report\n\nbody — with unicode\n";
    std::fs::write(shared::report_path(&fixture.data, stamp), markdown).expect("report");
    std::fs::create_dir_all(shared::reports_archive(&fixture.data)).expect("archive");
    std::fs::write(
        shared::archived_report_path(&fixture.data, "20260101T000000Z"),
        "# Archived\n",
    )
    .expect("archived");
    let served = fixture.start(retrospect).await;

    let response = fetch(served.addr, &format!("/api/retrospect/reports/{stamp}")).await;
    assert_eq!(response.status, 200);
    assert_eq!(
        response.header("content-type"),
        Some("text/markdown; charset=utf-8")
    );
    assert_eq!(response.body, markdown);

    for path in [
        "/api/retrospect/reports/not-a-stamp",
        "/api/retrospect/reports/20260101T000000Z",
        "/api/retrospect/reports/20260103T000000Z",
        "/api/retrospect/reports/%FF",
    ] {
        let response = fetch(served.addr, path).await;
        assert_eq!(response.status, 404, "{path}: {}", response.body);
        assert_eq!(
            response.header("content-type"),
            Some("application/json"),
            "{path}"
        );
        let body = body_json(&response);
        assert_eq!(body["code"], NOT_FOUND, "{path}");
        assert_eq!(
            body["message"], "there is no retrospective report with that stamp",
            "{path}"
        );
    }
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn a_draining_machine_refuses_the_trigger_with_503_draining() {
    let fixture = Fixture::new("drain");
    fixture.add_session(
        "20260101T000000Z-0123456789abcdef",
        "session.jsonl",
        TRANSCRIPT,
    );
    fixture.complete_plan("# Draining\n");
    let retrospect = Retrospective::new(
        fixture.data.clone(),
        fixture.projects.clone(),
        Some(fixture.broker.clone()),
    );
    let state = retrospective_state(&fixture._dir, fixture.config(), retrospect);
    state.drain.begin();
    let served = Served::start_with(
        http::router(state),
        Guards::from_config(&fixture.config()),
        Duration::from_secs(10),
    )
    .await;
    let response = post_retrospect(served.addr, MUTATING_HEADERS).await;
    assert_eq!(response.status, 503, "{}", response.body);
    let body = body_json(&response);
    assert_eq!(body["code"], DRAINING);
    assert_eq!(fixture.broker.run_calls(), 0);
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn a_runtime_failure_is_shown_in_status_until_the_next_successful_run_clears_it() {
    let fixture = Fixture::new("runtime-error");
    fixture.add_session(
        "20260101T000000Z-0123456789abcdef",
        "session.jsonl",
        TRANSCRIPT,
    );
    fixture.broker.set_plan(ScriptPlan {
        exit_code: 0,
        diagnostics: String::new(),
        report: Some("# Bad\n".to_string()),
        coverage: Some("not json".to_string()),
    });
    let retrospect = Retrospective::new(
        fixture.data.clone(),
        fixture.projects.clone(),
        Some(fixture.broker.clone()),
    );
    let served = fixture.start(retrospect.clone()).await;
    let started = post_retrospect(served.addr, MUTATING_HEADERS).await;
    assert_eq!(started.status, 202);
    settled(&retrospect).await;
    let status = body_json(&fetch(served.addr, "/api/retrospect").await);
    assert_eq!(status["running"], false);
    let error = status["error"].as_str().expect("error sentence");
    assert!(error.contains("coverage sidecar"), "{error}");
    assert_eq!(status["reports"].as_array().expect("reports").len(), 0);

    fixture.complete_plan("# Fixed\n\nbody\n");
    let started = post_retrospect(served.addr, MUTATING_HEADERS).await;
    assert_eq!(started.status, 202, "{}", started.body);
    settled(&retrospect).await;
    let status = body_json(&fetch(served.addr, "/api/retrospect").await);
    assert!(status["error"].is_null());
    assert_eq!(status["reports"][0]["title"], "Fixed");
    served.finish().await.expect("clean shutdown");
}
