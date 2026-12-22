//! Update HTTP surface: manifest kinds, guards, report relay/stale downgrade, log tail, trigger outcomes.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::http::Method;
use holosmith_controller::broker_client::FakeBroker;
use holosmith_controller::config::Config;
use holosmith_controller::http::error::{
    BAD_CLIENT, BAD_HOST, BAD_ORIGIN, DRAINING, UPDATE_RUNNING, UPDATE_UNAVAILABLE,
};
use holosmith_controller::http::{self, App, Guards, RouteKind};
use holosmith_controller::update::Update;
use holosmith_core::broker_protocol::{ExistsSubject, Operation, Outcome, UPDATER_CONTAINER_NAME};

mod support;
use support::{Response, Served, TempDir, fetch, request, update_state};

const ORIGIN: &str = "http://localhost:8080";
const LOOPBACK: &str = "127.0.0.1";

const MUTATING_HEADERS: &[(&str, &str)] = &[
    ("Host", LOOPBACK),
    ("Origin", ORIGIN),
    ("Content-Type", "application/json"),
    ("X-Holosmith-Client", "1"),
];

const IDLE_BODY: &str = r#"{"status":"idle","commit":null,"previous_commit":null,"started_at":null,"finished_at":null,"message":null}"#;

struct Fixture {
    _dir: TempDir,
    data: PathBuf,
    projects: PathBuf,
    broker: Arc<FakeBroker>,
}

impl Fixture {
    fn new(label: &str) -> Self {
        let dir = TempDir::new(&format!("update-api-{label}"));
        let data = dir.path().join("data");
        let projects = dir.path().join("projects");
        std::fs::create_dir_all(data.join("update")).expect("update dir");
        std::fs::create_dir_all(&projects).expect("projects");
        let broker = Arc::new(FakeBroker::new());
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

    fn update(&self) -> Update {
        Update::new(self.data.clone(), Some(self.broker.clone()))
    }

    fn update_without_broker(&self) -> Update {
        Update::new(self.data.clone(), None)
    }

    async fn start(&self, update: Update) -> Served {
        let state = update_state(&self._dir, self.config(), update);
        Served::start_with(
            http::router(state),
            Guards::from_config(&self.config()),
            Duration::from_secs(10),
        )
        .await
    }

    fn write_report(&self, body: &str) -> PathBuf {
        let path = self.data.join("update/report.json");
        std::fs::write(&path, body).expect("report written");
        path
    }

    fn write_log(&self, body: &str) -> PathBuf {
        let path = self.data.join("update/update.log");
        std::fs::write(&path, body).expect("log written");
        path
    }
}

async fn post_update(addr: std::net::SocketAddr, headers: &[(&str, &str)]) -> Response {
    let mut text = String::from("POST /api/update HTTP/1.1\r\n");
    for (name, value) in headers {
        text.push_str(&format!("{name}: {value}\r\n"));
    }
    text.push_str("Content-Length: 0\r\nConnection: close\r\n\r\n");
    request(addr, &text).await
}

fn body_json(response: &Response) -> serde_json::Value {
    serde_json::from_str(&response.body).expect("JSON body")
}

fn updater_exists(exists: bool) -> (Operation, Outcome) {
    (
        Operation::Exists {
            subject: ExistsSubject::Container,
            name: UPDATER_CONTAINER_NAME.to_string(),
        },
        Outcome::Exists { exists },
    )
}

#[test]
fn the_manifest_records_the_update_reads_and_mutating_trigger() {
    let fixture = Fixture::new("manifest");
    let state = update_state(&fixture._dir, fixture.config(), fixture.update());
    let app = App::new(http::router(state), Guards::from_config(&fixture.config()));
    let routes: Vec<(String, Method, RouteKind)> = app
        .manifest()
        .iter()
        .filter(|entry| entry.path.starts_with("/api/update"))
        .map(|entry| (entry.path.clone(), entry.method.clone(), entry.kind))
        .collect();
    assert_eq!(
        routes,
        [
            ("/api/update".to_string(), Method::GET, RouteKind::ReadOnly),
            ("/api/update".to_string(), Method::POST, RouteKind::Mutating),
            (
                "/api/update/log".to_string(),
                Method::GET,
                RouteKind::ReadOnly
            ),
        ]
    );
    assert!(
        !app.manifest()
            .iter()
            .any(|entry| entry.path.contains("/api/update/candidate")),
        "a candidate route exists"
    );
}

#[tokio::test]
async fn the_trigger_is_refused_without_the_mutation_headers() {
    let fixture = Fixture::new("guards");
    let served = fixture.start(fixture.update()).await;

    let missing_origin =
        post_update(served.addr, &[("Host", LOOPBACK), ("Content-Length", "0")]).await;
    assert_eq!(missing_origin.status, 403);
    assert_eq!(body_json(&missing_origin)["code"], BAD_ORIGIN);

    let missing_client = post_update(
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
    let response = post_update(served.addr, &bad_host).await;
    assert_eq!(response.status, 403);
    assert_eq!(body_json(&response)["code"], BAD_HOST);

    let accepted = post_update(served.addr, MUTATING_HEADERS).await;
    assert_eq!(accepted.status, 202, "{}", accepted.body);
    assert_eq!(body_json(&accepted), serde_json::json!({"started": true}));
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn get_update_answers_idle_with_no_report_and_needs_no_mutation_headers() {
    let fixture = Fixture::new("idle");
    let served = fixture.start(fixture.update()).await;
    let response = fetch(served.addr, "/api/update").await;
    assert_eq!(response.status, 200);
    assert_eq!(response.header("content-type"), Some("application/json"));
    assert_eq!(response.body, IDLE_BODY);
    assert_eq!(fixture.broker.operations(), Vec::new());
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn get_update_relays_the_report_file_across_a_controller_restart() {
    let fixture = Fixture::new("relay");
    let report = r#"{"status":"succeeded","commit":"abc1234","previous_commit":"def5678","started_at":1700000000,"finished_at":1700000042,"message":"deployed abc1234"}"#;
    fixture.write_report(report);
    let served = fixture.start(fixture.update()).await;
    let response = fetch(served.addr, "/api/update").await;
    assert_eq!(response.status, 200);
    assert_eq!(
        body_json(&response),
        serde_json::json!({
            "status": "succeeded",
            "commit": "abc1234",
            "previous_commit": "def5678",
            "started_at": 1700000000,
            "finished_at": 1700000042,
            "message": "deployed abc1234",
        })
    );
    served.finish().await.expect("clean shutdown");

    // A fresh state over the same data root answers the same report: it survives the updater's restart.
    let served = fixture.start(fixture.update()).await;
    let again = fetch(served.addr, "/api/update").await;
    assert_eq!(again.status, 200);
    assert_eq!(body_json(&again), body_json(&response));
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn get_update_downgrades_a_stale_running_report_without_writing_the_file() {
    let fixture = Fixture::new("stale");
    let path = fixture.write_report(
        r#"{"status":"running","commit":"abc1234","previous_commit":"def5678","started_at":1700000000,"finished_at":null,"message":null}"#,
    );
    let before = std::fs::read(&path).expect("report bytes");
    let (exists, outcome) = updater_exists(false);
    fixture.broker.respond(exists.clone(), outcome);
    let served = fixture.start(fixture.update()).await;

    let response = fetch(served.addr, "/api/update").await;
    assert_eq!(response.status, 200);
    let body = body_json(&response);
    assert_eq!(body["status"], "failed");
    assert_eq!(body["commit"], "abc1234");
    assert_eq!(body["previous_commit"], "def5678");
    assert_eq!(body["started_at"], 1700000000);
    assert!(body["finished_at"].as_u64().is_some(), "{}", response.body);
    assert_eq!(
        body["message"],
        "the updater container is gone, so it stopped without writing a result"
    );
    assert_eq!(std::fs::read(&path).expect("report bytes"), before);
    assert!(
        fixture
            .broker
            .operations()
            .iter()
            .any(|operation| operation == &exists),
        "{:?}",
        fixture.broker.operations()
    );
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn get_update_leaves_a_running_report_running_when_the_container_exists() {
    let fixture = Fixture::new("running-exists");
    fixture.write_report(
        r#"{"status":"running","commit":"abc1234","previous_commit":"def5678","started_at":1700000000,"finished_at":null,"message":null}"#,
    );
    let (exists, outcome) = updater_exists(true);
    fixture.broker.respond(exists, outcome);
    let served = fixture.start(fixture.update()).await;
    let response = fetch(served.addr, "/api/update").await;
    assert_eq!(response.status, 200);
    let body = body_json(&response);
    assert_eq!(body["status"], "running");
    assert_eq!(body["finished_at"], serde_json::Value::Null);
    assert_eq!(body["commit"], "abc1234");
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn get_update_leaves_a_running_report_running_when_the_broker_fails() {
    let fixture = Fixture::new("running-broker-down");
    fixture.write_report(
        r#"{"status":"running","commit":"abc1234","started_at":1700000000,"finished_at":null,"message":null}"#,
    );
    fixture
        .broker
        .fail_next("broker_unavailable", "the broker is down");
    let served = fixture.start(fixture.update()).await;
    let response = fetch(served.addr, "/api/update").await;
    assert_eq!(response.status, 200);
    let body = body_json(&response);
    assert_eq!(body["status"], "running");
    assert_eq!(body["commit"], "abc1234");
    assert_eq!(body["finished_at"], serde_json::Value::Null);
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn get_update_answers_idle_for_a_malformed_report() {
    let fixture = Fixture::new("malformed");
    fixture.write_report("{not json");
    let served = fixture.start(fixture.update()).await;
    let response = fetch(served.addr, "/api/update").await;
    assert_eq!(response.status, 200);
    assert_eq!(response.header("content-type"), Some("application/json"));
    assert_eq!(response.body, IDLE_BODY);
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn get_update_log_answers_the_log_file_or_empty_text() {
    let fixture = Fixture::new("log");
    let served = fixture.start(fixture.update()).await;

    let missing = fetch(served.addr, "/api/update/log").await;
    assert_eq!(missing.status, 200);
    assert_eq!(
        missing.header("content-type"),
        Some("text/plain; charset=utf-8")
    );
    assert_eq!(missing.body, "");

    let log = "step one\nstep two\n\u{00e9}\n";
    fixture.write_log(log);
    let response = fetch(served.addr, "/api/update/log").await;
    assert_eq!(response.status, 200);
    assert_eq!(
        response.header("content-type"),
        Some("text/plain; charset=utf-8")
    );
    assert_eq!(response.body, log);
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn post_update_answers_202_started_and_sends_one_launch_operation() {
    let fixture = Fixture::new("post-started");
    let served = fixture.start(fixture.update()).await;
    let response = post_update(served.addr, MUTATING_HEADERS).await;
    assert_eq!(response.status, 202, "{}", response.body);
    assert_eq!(body_json(&response), serde_json::json!({"started": true}));
    assert_eq!(fixture.broker.operations(), vec![Operation::LaunchUpdater]);
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn post_update_maps_update_running_to_409() {
    let fixture = Fixture::new("post-running");
    let sentence = "the updater container holosmith-updater already exists, so an update is already in progress";
    fixture.broker.fail_next("update_running", sentence);
    let served = fixture.start(fixture.update()).await;
    let response = post_update(served.addr, MUTATING_HEADERS).await;
    assert_eq!(response.status, 409, "{}", response.body);
    let body = body_json(&response);
    assert_eq!(body["code"], UPDATE_RUNNING);
    assert_eq!(body["message"], sentence);
    assert_eq!(fixture.broker.operations(), vec![Operation::LaunchUpdater]);
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn post_update_maps_other_refusals_and_a_missing_broker_to_409_unavailable() {
    let fixture = Fixture::new("post-refused");
    let sentence = "the Docker daemon could not complete the run container operation";
    fixture.broker.fail_next("docker_failed", sentence);
    let served = fixture.start(fixture.update()).await;
    let response = post_update(served.addr, MUTATING_HEADERS).await;
    assert_eq!(response.status, 409, "{}", response.body);
    let body = body_json(&response);
    assert_eq!(body["code"], UPDATE_UNAVAILABLE);
    assert_eq!(body["message"], sentence);
    served.finish().await.expect("clean shutdown");

    let fixture = Fixture::new("post-no-broker");
    let served = fixture.start(fixture.update_without_broker()).await;
    let response = post_update(served.addr, MUTATING_HEADERS).await;
    assert_eq!(response.status, 409, "{}", response.body);
    let body = body_json(&response);
    assert_eq!(body["code"], UPDATE_UNAVAILABLE);
    assert!(
        body["message"]
            .as_str()
            .expect("message")
            .contains("broker"),
        "{}",
        response.body
    );
    assert_eq!(fixture.broker.operations(), Vec::new());
    served.finish().await.expect("clean shutdown");
}

#[tokio::test]
async fn a_draining_machine_refuses_the_update_trigger_with_503_draining() {
    let fixture = Fixture::new("drain");
    let state = update_state(&fixture._dir, fixture.config(), fixture.update());
    state.drain.begin();
    let served = Served::start_with(
        http::router(state),
        Guards::from_config(&fixture.config()),
        Duration::from_secs(10),
    )
    .await;
    let response = post_update(served.addr, MUTATING_HEADERS).await;
    assert_eq!(response.status, 503, "{}", response.body);
    let body = body_json(&response);
    assert_eq!(body["code"], DRAINING);
    assert_eq!(fixture.broker.operations(), Vec::new());
    served.finish().await.expect("clean shutdown");
}
