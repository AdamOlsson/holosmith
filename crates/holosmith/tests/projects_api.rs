//! `GET /api/projects` and `POST /api/projects` as a client meets them (ADR-0189).
//!
//! The two routes the app's New-project and New-session sheets stand on: the list is what the sheet offers, and the
//! create is what the press sends. Each test starts the real `App` on an ephemeral port and talks HTTP/1.1 over a
//! socket, so the status, the headers and the bytes are the ones a browser gets; the projects are real git repositories
//! under the test's own projects root, because a project is a repository and a fake one would measure nothing.

use std::path::Path;
use std::time::Duration;

use holosmith::config::{Config, Role};
use holosmith::http::error::{
    BAD_BODY, BAD_PROJECT, PROJECT_EXISTS, SESSIONS_DISABLED, UNKNOWN_FIELD,
};
use holosmith::http::{self, App, Guards, RouteKind};

mod support;
use support::{Response, Served, TempDir, fetch, request, state_in};

const GRACE: Duration = Duration::from_secs(10);

/// `Config::default().control_origin`, which is what the default guards expect.
const ORIGIN: &str = "http://localhost:8080";

/// A machine whose data root and projects root are this test's own: the two are never the machine's, because reading
/// the running machine's projects would make these assertions a fact about the host.
fn config_in(dir: &TempDir) -> Config {
    Config {
        data_root: dir.path().join("data"),
        projects_root: dir.path().join("projects"),
        ..Config::default()
    }
}

fn projects_root(dir: &TempDir) -> std::path::PathBuf {
    dir.path().join("projects")
}

/// One `POST /api/projects` with the headers the guards require (ADR-0010).
async fn create(addr: std::net::SocketAddr, body: &str) -> Response {
    let text = format!(
        "POST /api/projects HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {ORIGIN}\r\n\
         Content-Type: application/json\r\nX-Holosmith-Client: 1\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    request(addr, &text).await
}

/// The list's body, asserting the status and the content type first: a status-only assertion is how a wrong contract
/// passes a test.
fn listed(response: &Response) -> serde_json::Value {
    assert_eq!(response.status, 200, "{}", response.body);
    assert_eq!(
        response.header("content-type"),
        Some("application/json"),
        "{}",
        response.body
    );
    serde_json::from_str(&response.body).expect("the list answers JSON")
}

/// A repository at `at` with one commit: a project a create would mount.
fn repository(at: &Path) {
    std::fs::create_dir_all(at).expect("the repository directory is creatable");
    support::git(at, &["init", "--quiet", "-b", "master"]);
    support::git(
        at,
        &[
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "the first commit",
        ],
    );
}

#[tokio::test]
async fn a_create_makes_master_one_commit_and_the_projects_own_file() {
    let dir = TempDir::new("projects-create");
    let served = Served::start(http::router(state_in(&dir, config_in(&dir))), GRACE).await;

    let made = create(served.addr, r#"{"name":"atlas"}"#).await;
    assert_eq!(made.status, 201, "{}", made.body);
    assert_eq!(made.header("content-type"), Some("application/json"));
    let body: serde_json::Value = serde_json::from_str(&made.body).expect("the answer is JSON");
    assert_eq!(
        body["name"].as_str(),
        Some("atlas"),
        "the answer names the project: {}",
        made.body
    );

    let project = projects_root(&dir).join("atlas");
    assert!(project.join(".git").is_dir(), "the project is a repository");
    // `master` explicitly: `[merge] targets` lists it, so the machine's `init.defaultBranch` must not decide the branch
    // a merge has to find.
    assert_eq!(
        support::git(&project, &["symbolic-ref", "--short", "HEAD"]),
        "master"
    );
    // One commit, holding the project's own file and nothing else: nothing else is written into a new project.
    assert_eq!(
        support::git(&project, &["rev-list", "--count", "HEAD"]),
        "1"
    );
    assert_eq!(
        support::git(&project, &["ls-tree", "-r", "--name-only", "HEAD"]),
        holosmith::projectfile::FILE
    );
    assert_eq!(
        support::git(&project, &["log", "-1", "--format=%s"]),
        holosmith::projectfile::COMMIT_MESSAGE
    );
    // And the bytes are the writer's, read back by the resolver's own reader: which image this project's sessions run
    // is now the project's statement rather than a path in this binary.
    assert_eq!(
        std::fs::read_to_string(project.join(holosmith::projectfile::FILE))
            .expect("the file is there"),
        holosmith::projectfile::render("atlas", holosmith::projectimage::DEFAULT_RECIPE)
    );
    assert_eq!(
        holosmith::projectfile::read(&project).expect("the file reads"),
        holosmith::projectfile::ProjectFile {
            dockerfile: holosmith::projectimage::DEFAULT_RECIPE.to_string()
        }
    );
    let resolved = holosmith::projectimage::resolve(&project, "atlas", "holosmith-base:0.1.0")
        .expect("a project with no recipe runs the base image");
    assert_eq!(resolved.image, "holosmith-base:0.1.0");
    assert_eq!(resolved.build, None, "a new project has nothing to build");

    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_name_the_machine_already_has_is_a_409_naming_what_is_in_the_way() {
    let dir = TempDir::new("projects-exists");
    let served = Served::start(http::router(state_in(&dir, config_in(&dir))), GRACE).await;
    assert_eq!(create(served.addr, r#"{"name":"taken"}"#).await.status, 201);

    let again = create(served.addr, r#"{"name":"taken"}"#).await;
    assert_eq!(again.status, 409, "{}", again.body);
    let body: serde_json::Value = serde_json::from_str(&again.body).expect("a refusal is JSON");
    assert_eq!(body["code"], PROJECT_EXISTS);
    let sentence = body["message"].as_str().expect("a refusal has a sentence");
    assert!(
        sentence.contains(&projects_root(&dir).join("taken").display().to_string()),
        "the sentence does not name the path that is in the way: {sentence}"
    );
    // A file, a directory and a link to nothing are all something at that path (`symlink_metadata`, and not `exists`),
    // and the second create above was the directory. The file is the arm a create that asked `is_dir` would miss.
    std::fs::write(projects_root(&dir).join("a-file"), "not a project\n")
        .expect("the file is writable");
    let file = create(served.addr, r#"{"name":"a-file"}"#).await;
    assert_eq!(file.status, 409, "{}", file.body);
    assert_eq!(
        std::fs::read_to_string(projects_root(&dir).join("a-file"))
            .expect("the file is still there"),
        "not a project\n",
        "a refusal wrote over what was in the way"
    );

    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_bad_name_or_body_is_refused_before_anything_is_written() {
    let dir = TempDir::new("projects-bad");
    let served = Served::start(http::router(state_in(&dir, config_in(&dir))), GRACE).await;

    // The request's own shape, and the same code a create of a *session* answers for the same rule.
    for (body, status, code) in [
        (r#"{"name":".."}"#, 422, BAD_PROJECT),
        // The reserved worktree directory passes the alphabet and is refused anyway: `worktree::projects` and `doctor`
        // both skip it, so a project there is one nothing lists.
        (r#"{"name":".worktrees"}"#, 422, BAD_PROJECT),
        (r#"{"name":"a/b"}"#, 422, BAD_PROJECT),
        (r#"{"name":""}"#, 422, BAD_PROJECT),
        (r#"{"name":"atlas","model":"x"}"#, 422, UNKNOWN_FIELD),
        (r#"{}"#, 422, BAD_BODY),
        (r#"not json"#, 422, BAD_BODY),
    ] {
        let refused = create(served.addr, body).await;
        assert_eq!(refused.status, status, "{body}: {}", refused.body);
        let answer: serde_json::Value =
            serde_json::from_str(&refused.body).expect("a refusal is JSON");
        assert_eq!(answer["code"], code, "{body}: {}", refused.body);
    }
    // Nothing was written, so the name each refusal mentioned is still free: the projects root is a directory this
    // machine made, and it holds no project.
    let listed = listed(&fetch(served.addr, "/api/projects").await);
    assert_eq!(listed["projects"].as_array().map(Vec::len), Some(0));

    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn the_list_is_the_names_a_create_would_accept() {
    let dir = TempDir::new("projects-list");
    let root = projects_root(&dir);
    std::fs::create_dir_all(&root).expect("the projects root is creatable");
    // Two projects, one directory a create would refuse, one that is not a directory, and the worktrees directory the
    // sessions hang off — which is inside the projects root and is not a project.
    repository(&root.join("plain"));
    repository(&root.join("second"));
    std::fs::create_dir_all(root.join("no-checkout")).expect("the directory is creatable");
    std::fs::write(root.join("no-checkout/README.md"), "not a repository\n")
        .expect("the file is writable");
    std::fs::create_dir_all(
        root.join(holosmith::worktree::WORKTREES)
            .join("0123456789abcdef"),
    )
    .expect("the worktrees directory is creatable");
    std::fs::write(root.join("notes.txt"), "not a project\n").expect("the file is writable");
    let served = Served::start(http::router(state_in(&dir, config_in(&dir))), GRACE).await;

    assert_eq!(create(served.addr, r#"{"name":"made"}"#).await.status, 201);
    let listed = listed(&fetch(served.addr, "/api/projects").await);
    assert_eq!(
        listed["projects"],
        serde_json::json!(["made", "plain", "second"]),
        "the list is not the names `holosmith project list` prints: {}",
        listed
    );

    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn a_hub_names_its_projects_and_makes_none() {
    let dir = TempDir::new("projects-hub");
    std::fs::create_dir_all(projects_root(&dir)).expect("the projects root is creatable");
    repository(&projects_root(&dir).join("existing"));
    let config = Config {
        role: Role::Hub,
        ..config_in(&dir)
    };
    let served = Served::start(http::router(state_in(&dir, config)), GRACE).await;

    // A read of this machine's own projects root is not a session, so a hub answers it: its projects are its own and
    // `doctor` asks a hub the same question.
    let listed = listed(&fetch(served.addr, "/api/projects").await);
    assert_eq!(listed["projects"], serde_json::json!(["existing"]));
    // Making one is starting something, which a hub does not do.
    let refused = create(served.addr, r#"{"name":"atlas"}"#).await;
    assert_eq!(refused.status, 403, "{}", refused.body);
    let answer: serde_json::Value = serde_json::from_str(&refused.body).expect("a refusal is JSON");
    assert_eq!(answer["code"], SESSIONS_DISABLED);
    assert!(
        !projects_root(&dir).join("atlas").exists(),
        "a refused create wrote the project anyway"
    );

    served.finish().await.expect("a clean shutdown");
}

#[tokio::test]
async fn the_two_routes_are_in_the_manifest_with_the_kinds_they_have() {
    // The kinds are what each helper declares and not what the method implies (ADR-0010): the list reads, the create
    // mutates, and every guard therefore applies to the press.
    let dir = TempDir::new("projects-manifest");
    let config = config_in(&dir);
    let app = App::new(
        http::router(state_in(&dir, config.clone())),
        Guards::from_config(&config),
    );
    let routes: Vec<(String, RouteKind)> = app
        .manifest()
        .iter()
        .filter(|entry| entry.path == "/api/projects")
        .map(|entry| (entry.method.to_string(), entry.kind))
        .collect();
    assert_eq!(
        routes,
        [
            ("GET".to_string(), RouteKind::ReadOnly),
            ("POST".to_string(), RouteKind::Mutating),
        ],
        "the projects collection is one read and one mutating route"
    );
}
