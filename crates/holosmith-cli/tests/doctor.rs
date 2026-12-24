//! `doctor`: the machine's fitness, check by check (spec item 10 §1 and §7, V2).
//!
//! These tests drive `doctor::run` over a machine they build: `git`, `df` and `openssl` are scripts the test
//! wrote (the `Tools` seam), the Compose plugin is a scripted process, and the daemon questions are a [`Machine`]
//! literal. That is the same discipline `tests/preflight.rs` established — a check about the host cannot be tested
//! against the host — and it is why these tests do not care which git version or free space the machine running
//! them has.
//!
//! The merge trial and the controller health probe are *measurements* rather than questions, and they are driven
//! for real: the merge trial runs a genuine `git` over a throwaway repository it creates and removes, and the health
//! probe asks a real loopback server.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use holosmith_cli::clock;
use holosmith_cli::config::Config;
use holosmith_cli::db::{self, Database, OpenOptions};
use holosmith_cli::doctor::{self, Depth, Machine, Report, Tools};
use holosmith_cli::host::{
    HostChecks,
    process::{Output, Scripted},
};
use holosmith_cli::images;
use holosmith_cli::key;
use holosmith_cli::preflight::{self, Check, Finding, Outcome};
use holosmith_cli::selftest;
use holosmith_core::dictation::DictationGpu;

mod support;
use support::TempDir;

/// Hold this for the whole body of a test here: one test at a time.
///
/// The same trap `tests/preflight.rs` documents: `exec` of a file any process holds open for writing fails with
/// `ETXTBSY`, and a forked child inherits the write descriptor of a shim written a moment earlier. Every test in
/// this file writes shims and then runs them, and nothing else in this binary forks, so serialising each whole
/// body is the whole fix.
fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// An executable shim for `name` answering `body`, in `dir`'s own `bin`.
fn shim(dir: &TempDir, name: &str, body: &str) -> PathBuf {
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).expect("the shim directory is creatable");
    let path = bin.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("a shim is writable");
    let mut permissions = std::fs::metadata(&path)
        .expect("the shim exists")
        .permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&path, permissions).expect("a shim is executable");
    path
}

/// A `git` shim answering `version` — and, because the merge trial asks a git more than its version, anything
/// else with exit 0 and one line, which is the *wrong* answer V2 exists to catch.
fn git_shim(dir: &TempDir, version: &str) -> PathBuf {
    shim(
        dir,
        "git",
        &format!(
            "case \"$1\" in\n  --version) echo 'git version {version}' ;;\n  *) echo 0000000000000000000000000000000000000000 ;;\nesac"
        ),
    )
}

/// A `df -Pk` shim answering `available_kb` free.
fn df_shim(dir: &TempDir, available_kb: u64) -> PathBuf {
    shim(
        dir,
        "df",
        &format!(
            "printf 'Filesystem 1024-blocks Used Available Capacity Mounted on\\n\
             /dev/mapper/root 1000000000 1 {available_kb} 1%% /\\n'"
        ),
    )
}

/// An `openssl` shim answering `version` with `version` — the one question `doctor --full` asks it.
///
/// A shim rather than the machine's own binary, for the reason `git` and `df` are shims here: ADR-0071's D9 justifies
/// the `Tools` field as *this* seam, and a test that ran the host's `openssl` would pass on this machine and fail on
/// one that serves perfectly well without it.
fn openssl_shim(dir: &TempDir, version: &str) -> PathBuf {
    shim(
        dir,
        "openssl",
        &format!("case \"$1\" in\n  version) echo 'OpenSSL {version}' ;;\n  *) exit 1 ;;\nesac"),
    )
}

/// Host checks answered by a stand-in process: `docker compose version` passes, and anything else is not asked.
fn host_checks() -> HostChecks {
    HostChecks::with_process(Arc::new(Scripted::new(
        |program: &Path, arguments: &[String]| {
            let words = arguments.join(" ");
            if words.contains("compose") {
                Ok(Output {
                    status: 0,
                    stdout: format!("{} Docker Compose version v5.6.1\n", program.display()),
                    stderr: String::new(),
                })
            } else {
                Ok(Output {
                    status: 1,
                    stdout: String::new(),
                    stderr: "unexpected docker command".to_string(),
                })
            }
        },
    )))
}

/// The tools a test built: git 2.43 (or `version`), 480 GB free and Compose answered by a stand-in process.
fn tools(dir: &TempDir, version: &str) -> Tools {
    Tools {
        preflight: preflight::Tools {
            git: git_shim(dir, version),
            df: df_shim(dir, 480_000_000),
            du: PathBuf::from("du"),
            openssl: openssl_shim(dir, "3.0.13 30 Jan 2024"),
        },
        host: host_checks(),
    }
}

/// The same tools, but with the machine's own `git` — for the arms whose subject *is* a real trial.
fn tools_with_real_git(dir: &TempDir) -> Tools {
    Tools {
        preflight: preflight::Tools {
            git: PathBuf::from("git"),
            df: df_shim(dir, 480_000_000),
            du: PathBuf::from("du"),
            openssl: openssl_shim(dir, "3.0.13 30 Jan 2024"),
        },
        ..tools(dir, "2.43.0")
    }
}

/// A config whose data root is inside `dir`, whose daemon is `docker_host`, and whose listeners are the kernel's.
fn config(dir: &TempDir, docker_host: Option<String>) -> Config {
    Config {
        data_root: dir.path().join("data"),
        // The projects root is the test's too, and it is not created: a machine's own would put its projects'
        // findings in a report whose list of checks is asserted word for word.
        projects_root: dir.path().join("projects"),
        docker_host,
        control_listen: "127.0.0.1:0".parse().expect("a listener address"),
        ..Config::default()
    }
}

/// The data root a running stack has: present on disk.
fn existing_data_root(config: &Config) {
    std::fs::create_dir_all(&config.data_root).expect("the data root is creatable");
    std::fs::set_permissions(&config.data_root, std::fs::Permissions::from_mode(0o755))
        .expect("the data root's mode is settable");
}

/// A loopback health server answering every request with this build's Holosmith payload.
fn health_server() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port is bindable");
    let address = listener.local_addr().expect("the address is known");
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut request = [0_u8; 512];
            let _ = stream.read(&mut request);
            let body = format!(
                r#"{{"name":"holosmith","version":"{}","uptime_s":0,"machine_name":"local","draining":false}}"#,
                holosmith_cli::VERSION
            );
            let answer = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(answer.as_bytes());
        }
    });
    address
}

/// A loopback server answering any request with one HTTP status and JSON body.
fn http_json_server(status: &'static str, body: &str) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port is bindable");
    let address = listener.local_addr().expect("the address is known");
    let body = body.to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut request = [0_u8; 512];
            let _ = stream.read(&mut request);
            let answer = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(answer.as_bytes());
        }
    });
    address
}

/// A readable operator-owned dictation model file under the config's data root.
fn dictation_model(config: &Config, bytes: usize) -> PathBuf {
    let path = config.dictation_model_path();
    let dir = path.parent().expect("model directory");
    std::fs::create_dir_all(dir).expect("model directory is creatable");
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
        .expect("model directory mode is settable");
    std::fs::write(&path, vec![0_u8; bytes]).expect("model file is writable");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
        .expect("model file mode is settable");
    path
}

/// A daemon that answers every `GET /_ping` the way a real one does, and how many it answered.
///
/// Unlike `tests/preflight.rs`'s one-shot socket, this one keeps listening: a `doctor` run asks once, and these
/// tests drive more than one run over the same machine (a quick run and several full ones), so a
/// socket that answered once would make every run after the first fail on the daemon rather than on its subject.
fn fake_daemon(path: &Path) -> Arc<AtomicUsize> {
    let listener = UnixListener::bind(path).expect("the test socket is bindable");
    let answered = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&answered);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut request = [0_u8; 512];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nApi-Version: 1.51\r\n\r\nOK");
            seen.fetch_add(1, Ordering::SeqCst);
        }
    });
    answered
}

/// A machine whose five container questions the test decides.
struct FakeMachine {
    running: Vec<&'static str>,
    image_pi: Result<String, String>,
    /// The image's `org.holosmith.*` labels: `Ok(None)` is an image built by another tool (`pi-agent:local`).
    image_labels: Result<Option<BTreeMap<String, String>>, String>,
    selftest: selftest::Outcome,
    /// Whether a project's image is on the daemon: the whole currency question for a tag that is a content
    /// address and carries no label to read.
    image_exists: bool,
    /// The host Docker runtimes this fake daemon offers.
    runtimes: Result<Vec<String>, String>,
    /// Device paths this fake host filesystem reports present.
    device_paths: Vec<PathBuf>,
}

impl FakeMachine {
    /// The machine `--full` passes on: every proxy up, the pinned pi, a measured isolation, and an image with no
    /// Holosmith labels — the supported by-hand image, whose label half the arms below compare.
    ///
    /// An image with no labels answers `null` from `{{json .Config.Labels}}`, which [`images::Images`]'s Docker impl
    /// turns into an **empty map**, not a `None` (that is "the image is not there"). The fake answers what the real
    /// reader answers, or the tests would prove an arm production can never reach.
    fn healthy() -> Self {
        Self {
            running: vec!["egress-proxy", "key-proxy", "mcp-proxy", "pinned-proxy"],
            image_pi: Ok(holosmith_cli::pins::pi_version().to_string()),
            image_labels: Ok(Some(BTreeMap::new())),
            selftest: selftest::Outcome::Passed,
            // A machine whose projects carry no recipe is the common one, and no image question is asked for it.
            image_exists: false,
            runtimes: Ok(vec!["runc".to_string(), "sysbox-runc".to_string()]),
            device_paths: Vec::new(),
        }
    }
}

impl Machine for FakeMachine {
    fn running(&self, name: &str) -> bool {
        self.running.contains(&name)
    }

    fn image_pi(&self, _image: &str) -> Result<String, String> {
        self.image_pi.clone()
    }

    fn image_labels(&self, _image: &str) -> Result<Option<BTreeMap<String, String>>, String> {
        self.image_labels.clone()
    }

    fn selftest(&self, _names: &selftest::Names, _image: &str) -> selftest::Outcome {
        self.selftest.clone()
    }

    fn image_exists(&self, _image: &str) -> bool {
        self.image_exists
    }

    fn runtimes(&self) -> Result<Vec<String>, String> {
        self.runtimes.clone()
    }

    fn device_present(&self, path: &Path) -> bool {
        self.device_paths.iter().any(|present| present == path)
    }
}

/// The finding whose check is `check`.
fn finding(report: &Report, check: Check) -> &Finding {
    report
        .findings
        .iter()
        .find(|finding| finding.check == check)
        .unwrap_or_else(|| panic!("no {check} finding in:\n{}", report.render()))
}

/// The `nth` finding whose check is `check` — the proxies.
fn nth(report: &Report, check: Check, index: usize) -> &Finding {
    let matches: Vec<&Finding> = report
        .findings
        .iter()
        .filter(|finding| finding.check == check)
        .collect();
    matches
        .get(index)
        .copied()
        .unwrap_or_else(|| panic!("no {index}th {check} finding in:\n{}", report.render()))
}

/// What a finding says, for a failure message.
fn says(finding: &Finding) -> &str {
    finding.sentence.as_str()
}

#[test]
fn a_clean_machine_passes_quick_with_its_whole_list_in_order() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-clean");
    let socket = dir.file("docker.sock");
    let answered = fake_daemon(&socket);
    let config = config(&dir, Some(format!("unix://{}", socket.display())));
    // A data root that exists is what `df`, the schema check and the modes check are about; the checks create
    existing_data_root(&config);
    let report = doctor::run(
        &config,
        Depth::Quick,
        &tools_with_real_git(&dir),
        &FakeMachine::healthy(),
    );

    assert!(
        answered.load(Ordering::SeqCst) > 0,
        "the daemon was never asked"
    );
    assert!(
        !report.failed(),
        "a clean machine failed:\n{}",
        report.render()
    );
    let words: Vec<&str> = report
        .findings
        .iter()
        .map(|finding| finding.check.as_str())
        .collect();
    assert_eq!(
        words,
        [
            "compose", "docker", "git", "merge", "disk", "database",
            // The archive last, and a pass: it is a fact about the data root, not a boot question.
            "archive"
        ],
        "the quick list is not the deployed environment's list, in order:\n{}",
        report.render()
    );
    for check in [
        Check::Compose,
        Check::Docker,
        Check::Git,
        Check::Merge,
        Check::Disk,
        Check::Database,
    ] {
        assert_eq!(
            finding(&report, check).outcome,
            Outcome::Pass,
            "{} did not pass: {}",
            check,
            says(finding(&report, check))
        );
    }
    assert_eq!(
        report.render().lines().last(),
        Some("doctor: 7 findings: 7 pass, 0 fail, 0 unknown, 0 info"),
        "the tally is not one line of the report"
    );
}

/// One line per project saying which image its sessions run, sorted by name, and **never** a failure — the
/// acceptance's three arms over a fixture projects root, through the report's own shape rather than the arms'
/// ([`holosmith_cli::doctor`]'s unit test is that half).
///
/// The fixture has the four shapes a machine can be in: a project with no recipe, one whose recipe is written and
/// built, one whose recipe is written and not built, and one whose recipe is empty — which the create refuses and
/// which this report may only mention. `.worktrees` sits beside them and is not a project.
#[test]
fn every_project_is_one_line_saying_which_image_its_sessions_run() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-projects");
    let socket = dir.file("docker.sock");
    fake_daemon(&socket);
    let config = config(&dir, Some(format!("unix://{}", socket.display())));
    existing_data_root(&config);
    let projects = config.projects_root.clone();
    // Sorted order is the assertion, and it is not the order they are made in.
    for name in ["zeta", "alpha"] {
        std::fs::create_dir_all(projects.join(name)).expect("the project is creatable");
    }
    for (name, recipe) in [("beta", "FROM holosmith-base:0.1.0\n"), ("gamma", "")] {
        std::fs::create_dir_all(projects.join(name).join("docker"))
            .expect("the recipe's directory is creatable");
        std::fs::write(
            projects
                .join(name)
                .join(holosmith_cli::projectimage::DEFAULT_RECIPE),
            recipe,
        )
        .expect("the recipe is writable");
    }
    std::fs::create_dir_all(
        projects
            .join(holosmith_cli::worktree::WORKTREES)
            .join("0123456789abcdef"),
    )
    .expect("the worktree directory is creatable");

    let report = doctor::run(
        &config,
        Depth::Quick,
        &tools_with_real_git(&dir),
        &FakeMachine::healthy(),
    );
    let lines: Vec<&Finding> = report
        .findings
        .iter()
        .filter(|finding| finding.check == Check::Project)
        .collect();
    assert_eq!(lines.len(), 4, "{}", report.render());
    // Sorted by project name, so one machine's report is one report. The sentence names its project in every
    // arm: the unusable-recipe one names the path, which holds the name.
    for (finding, project) in lines.iter().zip(["alpha", "beta", "gamma", "zeta"]) {
        assert!(
            finding.sentence.contains(project),
            "{} does not name {project}",
            finding.sentence
        );
        assert_ne!(finding.outcome, Outcome::Fail, "{}", finding.sentence);
    }
    // The no-recipe arms name the base image and what it lacks; the unbuilt one says when it will be built; and
    // the unusable one names the path the create would refuse over.
    assert_eq!(lines[0].outcome, Outcome::Information);
    assert!(
        lines[0].sentence.contains(&config.base_image) && lines[0].sentence.contains("no compiler"),
        "{}",
        lines[0].sentence
    );
    assert_eq!(lines[1].outcome, Outcome::Information);
    assert!(
        lines[1]
            .sentence
            .contains("will be built on the first session"),
        "{}",
        lines[1].sentence
    );
    assert_eq!(lines[2].outcome, Outcome::Information);
    assert!(
        lines[2].sentence.contains("docker/Dockerfile"),
        "{}",
        lines[2].sentence
    );
    assert_eq!(lines[3].outcome, Outcome::Information);
    // A report with four informations and nothing else is still a machine `serve` starts, and the tally counts them.
    assert!(!report.failed(), "{}", report.render());
    let tally = report.render();
    let tally = tally.lines().last().unwrap_or_default();
    assert!(
        tally.ends_with("11 findings: 7 pass, 0 fail, 0 unknown, 4 info"),
        "the tally does not count the four informations: {tally}"
    );
    assert!(
        !report.render().contains(holosmith_cli::worktree::WORKTREES),
        "the worktree directory was reported as a project:\n{}",
        report.render()
    );

    // And the daemon that has the recipe's image turns that one line into a pass carrying the tag.
    let built = FakeMachine {
        image_exists: true,
        ..FakeMachine::healthy()
    };
    let report = doctor::run(&config, Depth::Quick, &tools_with_real_git(&dir), &built);
    let beta = report
        .findings
        .iter()
        .find(|finding| finding.check == Check::Project && finding.sentence.starts_with("beta"))
        .unwrap_or_else(|| panic!("no beta finding in:\n{}", report.render()));
    assert_eq!(beta.outcome, Outcome::Pass, "{}", beta.sentence);
    assert!(
        beta.sentence.contains("hs-beta:"),
        "the pass does not carry the tag: {}",
        beta.sentence
    );
    // A projects root that is not there has no projects and so no lines, which is not a failure either.
    let mut missing = config.clone();
    missing.projects_root = dir.file("no-projects-here");
    let report = doctor::run(&missing, Depth::Quick, &tools_with_real_git(&dir), &built);
    assert!(
        report
            .findings
            .iter()
            .all(|finding| finding.check != Check::Project),
        "a machine with no projects root reported a project:\n{}",
        report.render()
    );
}

#[test]
fn doctor_reports_runtime_and_device_mappings_and_project_requests_clearly() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-catalogues");
    let socket = dir.file("docker.sock");
    fake_daemon(&socket);
    let mut cfg = config(&dir, Some(format!("unix://{}", socket.display())));
    existing_data_root(&cfg);
    let projects = cfg.projects_root.clone();
    let configured_device = dir.file("present-device");
    let missing_device = dir.file("missing-device");
    std::fs::write(&configured_device, "").expect("device stand-in");
    let configured_device = std::fs::canonicalize(&configured_device).expect("canonical device");

    cfg.runtimes.insert(
        holosmith_cli::runtime::RuntimeName::parse("sysbox").expect("runtime name"),
        "sysbox-runc".to_string(),
    );
    cfg.devices.insert(
        holosmith_cli::device::DeviceName::parse("esp32").expect("device name"),
        holosmith_cli::device::DeviceBinding::new(&configured_device).gid(993),
    );
    cfg.devices.insert(
        holosmith_cli::device::DeviceName::parse("missing").expect("device name"),
        holosmith_cli::device::DeviceBinding::new(&missing_device),
    );
    cfg.devices.insert(
        holosmith_cli::device::DeviceName::parse("restricted").expect("device name"),
        holosmith_cli::device::DeviceBinding::new(&configured_device)
            .restricted_to(vec!["elsewhere".to_string()]),
    );

    let demo = projects.join("demo");
    std::fs::create_dir_all(&demo).expect("project dir");
    std::fs::write(
        demo.join(holosmith_cli::projectfile::FILE),
        r#"name = "demo"
dockerfile = "docker/Dockerfile"

[session]
runtime = "sysbox"
devices = ["esp32", "missing", "restricted", "camera"]
"#,
    )
    .expect("project file");
    let unmapped = projects.join("unmapped");
    std::fs::create_dir_all(&unmapped).expect("project dir");
    std::fs::write(
        unmapped.join(holosmith_cli::projectfile::FILE),
        "name = \"unmapped\"\n[session]\nruntime = \"gpu\"\n",
    )
    .expect("project file");

    let machine = FakeMachine {
        runtimes: Ok(vec!["runc".to_string(), "sysbox-runc".to_string()]),
        device_paths: vec![configured_device.clone()],
        ..FakeMachine::healthy()
    };
    let report = doctor::run(&cfg, Depth::Quick, &tools_with_real_git(&dir), &machine);
    let runtime_lines: Vec<&Finding> = report
        .findings
        .iter()
        .filter(|finding| finding.check == Check::Runtime)
        .collect();
    let device_lines: Vec<&Finding> = report
        .findings
        .iter()
        .filter(|finding| finding.check == Check::Device)
        .collect();
    assert!(
        runtime_lines
            .iter()
            .any(|finding| finding.outcome == Outcome::Pass
                && finding.sentence.contains("sysbox")
                && finding.sentence.contains("sysbox-runc")),
        "no passing runtime mapping line:\n{}",
        report.render()
    );
    assert!(
        runtime_lines
            .iter()
            .any(|finding| finding.outcome == Outcome::Information
                && finding.sentence.contains("unmapped")
                && finding.sentence.contains("gpu")
                && finding.sentence.contains("[runtimes]")),
        "no missing runtime mapping line:\n{}",
        report.render()
    );
    for needle in ["esp32", "missing", "restricted", "camera"] {
        assert!(
            device_lines
                .iter()
                .any(|finding| finding.sentence.contains(needle)),
            "no device line names {needle}:\n{}",
            report.render()
        );
    }
    assert!(
        device_lines
            .iter()
            .any(|finding| finding.outcome == Outcome::Pass
                && finding.sentence.contains("esp32")
                && finding
                    .sentence
                    .contains(&configured_device.display().to_string())),
        "no passing device mapping line:\n{}",
        report.render()
    );
    let missing_line = device_lines
        .iter()
        .find(|finding| {
            finding.outcome == Outcome::Information && finding.sentence.contains("not present")
        })
        .expect("missing device line");
    assert!(
        missing_line.sentence.contains("resume or recreate"),
        "missing device line does not explain hotplug: {}",
        missing_line.sentence
    );
    assert!(
        !report.failed(),
        "catalogue lines must not fail doctor --quick:\n{}",
        report.render()
    );
    assert!(
        runtime_lines
            .iter()
            .chain(device_lines.iter())
            .filter(|finding| finding.outcome != Outcome::Pass)
            .all(|finding| finding.outcome == Outcome::Information),
        "a quick catalogue problem was not informational:\n{}",
        report.render()
    );
    assert!(
        device_lines.iter().any(|finding| finding
            .sentence
            .contains("not approved for the project `demo`")),
        "restricted device line does not name the refusal:\n{}",
        report.render()
    );
    assert!(
        device_lines
            .iter()
            .any(|finding| finding.sentence.contains("not mapped on this machine")),
        "unknown device line does not name the mapping:\n{}",
        report.render()
    );

    // `--full` is the deeper reading: the same catalogue problems are failures there.
    let full = doctor::run(&cfg, Depth::Full, &tools_with_real_git(&dir), &machine);
    assert!(
        full.failed(),
        "catalogue failures must fail doctor --full:\n{}",
        full.render()
    );
    assert!(
        full.findings.iter().any(|finding| {
            finding.check == Check::Runtime
                && finding.outcome == Outcome::Fail
                && finding.sentence.contains("gpu")
        }),
        "no failing full runtime mapping line:\n{}",
        full.render()
    );
    assert!(
        full.findings.iter().any(|finding| {
            finding.check == Check::Device
                && finding.outcome == Outcome::Fail
                && finding.sentence.contains("not present")
        }),
        "no failing full device line:\n{}",
        full.render()
    );

    // A configured runtime the daemon does not offer is information in quick, naming both names without an
    // internal refusal code, and a failure in full.
    let unavailable = FakeMachine {
        runtimes: Ok(vec!["runc".to_string()]),
        device_paths: machine.device_paths.clone(),
        ..FakeMachine::healthy()
    };
    let report = doctor::run(&cfg, Depth::Quick, &tools_with_real_git(&dir), &unavailable);
    let unavailable_line = report
        .findings
        .iter()
        .find(|finding| {
            finding.check == Check::Runtime
                && finding.outcome == Outcome::Information
                && finding.sentence.contains("sysbox-runc")
        })
        .unwrap_or_else(|| panic!("no unavailable runtime line:\n{}", report.render()));
    assert!(
        unavailable_line.sentence.contains("sysbox"),
        "{}",
        unavailable_line.sentence
    );
    assert!(
        !unavailable_line.sentence.contains("runtime_unavailable"),
        "the doctor line leaked the internal refusal code: {}",
        unavailable_line.sentence
    );
    let full = doctor::run(&cfg, Depth::Full, &tools_with_real_git(&dir), &unavailable);
    assert!(
        full.findings.iter().any(|finding| {
            finding.check == Check::Runtime
                && finding.outcome == Outcome::Fail
                && finding.sentence.contains("sysbox-runc")
        }),
        "no failing full unavailable runtime line:\n{}",
        full.render()
    );

    // No custom mapping and no project request leaves the report with no runtime/device lines.
    let mut plain = config(&dir, Some(format!("unix://{}", socket.display())));
    plain.projects_root = dir.file("no-projects-here");
    let report = doctor::run(&plain, Depth::Quick, &tools_with_real_git(&dir), &machine);
    assert!(
        report
            .findings
            .iter()
            .all(|finding| finding.check != Check::Runtime && finding.check != Check::Device),
        "a plain machine reported catalogue lines:\n{}",
        report.render()
    );
}

#[test]
fn a_docker_that_does_not_answer_is_one_failure_and_the_rest_still_prints() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-no-daemon");
    let config = config(
        &dir,
        Some(format!("unix://{}", dir.file("absent.sock").display())),
    );
    existing_data_root(&config);
    let report = doctor::run(
        &config,
        Depth::Quick,
        &tools_with_real_git(&dir),
        &FakeMachine::healthy(),
    );

    let docker = finding(&report, Check::Docker);
    assert_eq!(docker.outcome, Outcome::Fail);
    // The same sentence `serve` refuses with: both numbers, and both fixes.
    assert!(says(docker).contains("start it with"), "{}", says(docker));
    assert!(says(docker).contains("docker_host"), "{}", says(docker));
    assert!(report.failed());
    assert_eq!(
        report.failures().count(),
        1,
        "one failure was reported twice"
    );
    // A machine missing one thing must still be diagnosable for the rest (ADR-0006's rule for config).
    for check in [Check::Git, Check::Disk, Check::Database] {
        finding(&report, check);
    }

    // And `--full` does not turn one failure into four: its container checks are "not measured".
    let report = doctor::run(
        &config,
        Depth::Full,
        &tools_with_real_git(&dir),
        &FakeMachine::healthy(),
    );
    for check in [Check::Network, Check::Proxy, Check::Image] {
        let finding = finding(&report, check);
        assert_eq!(
            finding.outcome,
            Outcome::Unknown,
            "{} claimed a verdict without a daemon: {}",
            check,
            says(finding)
        );
        assert!(
            says(finding).contains("docker check"),
            "{} does not say why it was not measured: {}",
            check,
            says(finding)
        );
    }
}

#[test]
fn the_merge_trial_measures_a_real_repository_and_refuses_a_git_that_answers_wrong() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-merge");
    let socket = dir.file("docker.sock");
    fake_daemon(&socket);
    let config = config(&dir, Some(format!("unix://{}", socket.display())));
    existing_data_root(&config);
    if std::process::Command::new("git")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("SKIP: this machine has no git");
        return;
    }

    // A real git: V2's two answers, measured on a repository the check creates and removes.
    let report = doctor::run(
        &config,
        Depth::Quick,
        &tools_with_real_git(&dir),
        &FakeMachine::healthy(),
    );
    let merge = finding(&report, Check::Merge);
    assert_eq!(merge.outcome, Outcome::Pass, "{}", says(merge));
    assert!(says(merge).contains("merge-tree"), "{}", says(merge));

    // A git that reports a new version and answers `merge-tree` with one exit code for both trials is exactly
    // the build V2 forbids, and the check must see it.
    let wrong = TempDir::new("doctor-merge-wrong");
    let tools = tools(&wrong, "2.43.0");
    let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    assert_eq!(finding(&report, Check::Git).outcome, Outcome::Pass);
    let merge = finding(&report, Check::Merge);
    assert_eq!(merge.outcome, Outcome::Fail, "{}", says(merge));
    assert!(says(merge).contains("does not behave"), "{}", says(merge));
}

#[test]
fn an_old_git_fails_the_version_and_leaves_the_merge_trial_unmeasured() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-old-git");
    let socket = dir.file("docker.sock");
    fake_daemon(&socket);
    let config = config(&dir, Some(format!("unix://{}", socket.display())));
    existing_data_root(&config);
    // The shim answers a new git's version but not a new git's `merge-tree` (it exits 0 for both trials), so a
    // merge check that ran would *fail*: that it is "not measured" instead is the evidence the version is what
    // stopped it, and the run has one failure rather than two.
    let report = doctor::run(
        &config,
        Depth::Quick,
        &tools(&dir, "2.37.4"),
        &FakeMachine::healthy(),
    );
    let git = finding(&report, Check::Git);
    assert_eq!(git.outcome, Outcome::Fail);
    assert!(says(git).contains("2.38"), "{}", says(git));
    let merge = finding(&report, Check::Merge);
    assert_eq!(merge.outcome, Outcome::Unknown, "{}", says(merge));
    assert!(says(merge).contains("not measured"), "{}", says(merge));
    // The decision the acceptance asks for, in the sentence an operator reads.
    assert!(
        says(merge).contains("fallback is not implemented"),
        "{}",
        says(merge)
    );
    assert!(report.failed(), "an old git must fail `doctor`");
    assert_eq!(report.failures().count(), 1, "one failure for one cause");
}

#[test]
fn compose_is_the_host_requirement_doctor_checks() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-host");
    let socket = dir.file("docker.sock");
    fake_daemon(&socket);
    let config = config(&dir, Some(format!("unix://{}", socket.display())));
    existing_data_root(&config);
    let tools = tools_with_real_git(&dir);
    let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    assert_eq!(finding(&report, Check::Compose).outcome, Outcome::Pass);
    assert!(!report.failed(), "{}", report.render());

    // No Compose plugin is a failure naming the plugin.
    let no_compose = Tools {
        host: HostChecks::with_process(Arc::new(Scripted::new(|_, _| {
            Ok(Output {
                status: 1,
                stdout: String::new(),
                stderr: "docker: 'compose' is not a docker command.".to_string(),
            })
        }))),
        ..tools_with_real_git(&dir)
    };
    let report = doctor::run(&config, Depth::Quick, &no_compose, &FakeMachine::healthy());
    let compose = finding(&report, Check::Compose);
    assert_eq!(compose.outcome, Outcome::Fail, "{}", compose.sentence);
    assert!(
        compose.sentence.contains("Docker Compose plugin"),
        "{}",
        compose.sentence
    );
}

#[test]
fn database_findings_cover_absent_empty_current_mismatch_and_unreadable() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-database");
    let socket = dir.file("docker.sock");
    fake_daemon(&socket);
    let mut config = config(&dir, Some(format!("unix://{}", socket.display())));
    config.data_root = dir.file("data");
    existing_data_root(&config);
    let tools = tools(&dir, "2.43.0");
    let path = config.data_root.join(db::DATABASE_FILE);

    // No file: a machine that never served, which is not a finding.
    let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    let database = finding(&report, Check::Database);
    assert_eq!(database.outcome, Outcome::Pass, "{}", says(database));
    assert!(says(database).contains("no database"), "{}", says(database));

    // An empty file: the controller creates the schema on first start.
    std::fs::write(&path, "").expect("the empty file is writable");
    let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    let database = finding(&report, Check::Database);
    assert_eq!(database.outcome, Outcome::Pass, "{}", says(database));
    assert!(says(database).contains("is empty"), "{}", says(database));

    // This release's schema: the state a serving machine is in.
    {
        let database = Database::open(&path, OpenOptions::default(), clock::unix_now())
            .expect("the scratch database opens");
        assert_eq!(
            database.schema_version(),
            holosmith_cli::schema::SCHEMA_VERSION
        );
    }
    let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    let database = finding(&report, Check::Database);
    assert_eq!(database.outcome, Outcome::Pass, "{}", says(database));
    assert!(
        says(database).contains(&format!(
            "is at schema {}",
            holosmith_cli::schema::SCHEMA_VERSION
        )),
        "{}",
        says(database)
    );

    // Both mismatches refuse with the one sentence, and reading the database changes nothing.
    for recorded in [
        holosmith_cli::schema::SCHEMA_VERSION - 1,
        holosmith_cli::schema::SCHEMA_VERSION + 1,
    ] {
        let connection = rusqlite::Connection::open(&path).expect("the scratch database reopens");
        connection
            .execute("DELETE FROM schema_version", [])
            .expect("the version row is deletable");
        connection
            .execute(
                "INSERT INTO schema_version (version, applied_at) VALUES (?1, 0)",
                [recorded],
            )
            .expect("the foreign version row is writable");
        drop(connection);

        let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
        let database = finding(&report, Check::Database);
        assert_eq!(database.outcome, Outcome::Fail, "{}", says(database));
        assert_eq!(
            says(database),
            holosmith_cli::schema::mismatch_sentence(&path, recorded),
            "the doctor did not use the one refusal sentence"
        );
        assert!(
            says(database).contains(&path.display().to_string())
                && says(database).contains("does not migrate old databases")
                && says(database).contains("delete and recreate the data directory"),
            "{}",
            says(database)
        );
        assert_eq!(
            db::schema_state(&path).expect("the file is readable"),
            db::SchemaState::Mismatch(recorded),
            "the doctor rewrote the database it was asked to refuse"
        );
    }

    // A file that is not a SQLite database at all is a failure, because `serve` cannot open it either and
    // `unknown` would hide the one thing to fix.
    std::fs::write(&path, "this is not a database").expect("the scratch file is writable");
    let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    let database = finding(&report, Check::Database);
    assert_eq!(database.outcome, Outcome::Fail, "{}", says(database));
    assert!(
        says(database).contains("could not be read"),
        "{}",
        says(database)
    );
}

#[test]
fn full_adds_the_self_test_the_proxies_and_the_image() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-full");
    let socket = dir.file("docker.sock");
    fake_daemon(&socket);
    let mut config = config(&dir, Some(format!("unix://{}", socket.display())));
    config.control_listen = health_server();
    existing_data_root(&config);
    let tools = tools_with_real_git(&dir);

    let report = doctor::run(&config, Depth::Full, &tools, &FakeMachine::healthy());
    assert!(
        !report.failed(),
        "a healthy full run failed:\n{}",
        report.render()
    );
    for check in [
        Check::Network,
        Check::Proxy,
        Check::Image,
        Check::Controller,
    ] {
        assert_eq!(
            finding(&report, check).outcome,
            Outcome::Pass,
            "{} did not pass: {}",
            check,
            says(finding(&report, check))
        );
    }
    assert!(
        says(finding(&report, Check::Image)).contains(holosmith_cli::pins::pi_version()),
        "the image pass does not name the pinned version: {}",
        says(finding(&report, Check::Image))
    );
    // Every proxy, by its fixed name — one line each, because `egress-proxy`, `key-proxy`, `mcp-proxy` and
    // `pinned-proxy` are four different facts about the machine.
    assert!(says(nth(&report, Check::Proxy, 0)).contains("egress-proxy"));
    assert!(says(nth(&report, Check::Proxy, 1)).contains("key-proxy"));
    assert!(says(nth(&report, Check::Proxy, 2)).contains("mcp-proxy"));
    assert!(says(nth(&report, Check::Proxy, 3)).contains("pinned-proxy"));
    assert!(
        says(nth(&report, Check::Proxy, 2)).contains(holosmith_cli::mcpproxy::MCP_PROXY_ALIAS),
        "the MCP proxy's line does not name the alias a session resolves it by"
    );
    assert!(
        says(nth(&report, Check::Proxy, 3)).contains(holosmith_cli::pinned::PINNED_PROXY_ALIAS),
        "the pinned-source proxy's line does not name the alias a session resolves it by"
    );
    assert_eq!(report.render().matches("proxy: pass:").count(), 4);

    // And the failing arms: a proxy that is not running, an image that runs another pi, and a self-test that
    // measured a leak. Each is one line, and the run fails.
    let unhealthy = FakeMachine {
        running: Vec::new(),
        image_pi: Err("no such image".to_string()),
        selftest: selftest::Outcome::Failed("a container reached 1.1.1.1:443".to_string()),
        ..FakeMachine::healthy()
    };
    let report = doctor::run(&config, Depth::Full, &tools, &unhealthy);
    assert_eq!(finding(&report, Check::Proxy).outcome, Outcome::Fail);
    assert!(says(finding(&report, Check::Proxy)).contains("not running"));
    let image = finding(&report, Check::Image);
    assert_eq!(image.outcome, Outcome::Fail);
    assert!(says(image).contains("did not run"), "{}", says(image));
    let network = finding(&report, Check::Network);
    assert_eq!(network.outcome, Outcome::Fail);
    assert_eq!(says(network), "a container reached 1.1.1.1:443");
    assert!(report.failed());

    // A wrong pi is the other image arm: the sentence is the one fails a session with, naming both
    // versions.
    let wrong_pi = FakeMachine {
        image_pi: Ok("0.0.0-not-the-pinned-one".to_string()),
        ..FakeMachine::healthy()
    };
    let report = doctor::run(&config, Depth::Full, &tools, &wrong_pi);
    let image = finding(&report, Check::Image);
    assert_eq!(image.outcome, Outcome::Fail);
    assert!(
        says(image).contains("0.0.0-not-the-pinned-one")
            && says(image).contains("rebuild that image"),
        "the sentence is not the one a session fails with: {}",
        says(image)
    );
}

#[test]
fn quick_does_not_probe_the_controller_and_full_fails_when_it_does_not_answer() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-controller");
    let socket = dir.file("docker.sock");
    fake_daemon(&socket);
    let config = config(&dir, Some(format!("unix://{}", socket.display())));
    existing_data_root(&config);
    let tools = tools_with_real_git(&dir);

    let quick = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    assert!(
        quick.findings.iter().all(|f| f.check != Check::Controller),
        "quick asked the controller:\n{}",
        quick.render()
    );

    let mut down = config.clone();
    let port = TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
        .port();
    down.control_listen = format!("127.0.0.1:{port}")
        .parse()
        .expect("a loopback address");
    let full = doctor::run(&down, Depth::Full, &tools, &FakeMachine::healthy());
    let controller = finding(&full, Check::Controller);
    assert_eq!(controller.outcome, Outcome::Fail, "{}", says(controller));
    assert!(
        says(controller).contains("GET /api/health"),
        "{}",
        says(controller)
    );
    assert!(full.failed());
}

/// The report's shape for a stored tool key: `--quick` says nothing about one at all, `--full` asks once per
/// `key::TOOLS` row, and a machine holding no key is one `unknown` line each in the MCP proxy's own sentence.
///
/// Nothing here touches a socket. The probe is spent only when a key is stored, so a machine with none is measured by
/// the store — which is the point of the check and the reason this test needs no network. The unreadable store at the
/// end is the arm a store the operator's own umask broke would meet: one failure per row, naming the path.
#[test]
fn a_stored_tool_key_is_one_unknown_line_per_row_and_quick_asks_nothing() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-key-lines");
    let socket = dir.file("docker.sock");
    fake_daemon(&socket);
    let mut config = config(&dir, Some(format!("unix://{}", socket.display())));
    existing_data_root(&config);
    let tools = tools_with_real_git(&dir);

    // `--quick` is the unit's `ExecStartPre`, so the check is not in its list at all — a line there is a boot a
    // refused key could refuse (ADR-0101's D2). The `linear` line is the same depth's for the same reason: a
    // configured mode with no key still serves (ADR-0157).
    let quick = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    assert!(
        quick
            .findings
            .iter()
            .all(|finding| finding.check != Check::ToolKey && finding.check != Check::Linear),
        "--quick asked about a stored key or a Linear configuration:\n{}",
        quick.render()
    );
    assert!(
        quick
            .render()
            .lines()
            .all(|line| { !line.starts_with("tool-key") && !line.starts_with("linear") }),
        "--quick printed a tool-key or linear line:\n{}",
        quick.render()
    );

    let asked = |report: &Report| -> Vec<Finding> {
        report
            .findings
            .iter()
            .filter(|finding| finding.check == Check::ToolKey)
            .cloned()
            .collect()
    };

    // `--full` asks once per row, and no key stored is the proxy's own 503 sentence, the same words a session's tool
    // call gets.
    let full = doctor::run(&config, Depth::Full, &tools, &FakeMachine::healthy());
    let rows = asked(&full);
    assert_eq!(
        rows.len(),
        key::TOOLS.len(),
        "one line per tool row:\n{}",
        full.render()
    );
    // …and once about the machine's own Linear configuration, which this fixture keeps at the default `off`: nothing is
    // configured, so there is no verdict and the line says which word would configure one.
    let linear = finding(&full, Check::Linear);
    assert_eq!(linear.outcome, Outcome::Unknown, "{}", says(linear));
    assert!(
        says(linear).contains("[linear] mcp is off") && says(linear).contains("readonly or write"),
        "the off line does not say what configures one: {}",
        says(linear)
    );
    assert_eq!(
        full.findings
            .iter()
            .filter(|finding| finding.check == Check::Linear)
            .count(),
        1,
        "one linear line, not one per tool row:\n{}",
        full.render()
    );
    for (finding, tool) in rows.iter().zip(key::TOOLS) {
        assert_eq!(finding.outcome, Outcome::Unknown, "{}", says(finding));
        assert_eq!(
            finding.sentence,
            holosmith_cli::mcpproxy::no_key_sentence(tool.id)
        );
        assert!(
            says(finding).contains(&format!("`holosmith key set {}`", tool.id)),
            "the line names no command that stores one: {}",
            says(finding)
        );
    }

    // A store this build cannot read is the failure arm, and it carries the path and the command that rewrites it. The
    // mode is set before the store is broken, because `off` answers before the store is read and this is the arm where
    // the two lines have to defer to each other.
    let secrets = config.data_root.join("secrets");
    config.linear.mcp = holosmith_cli::config::LinearMcp::Write;
    std::fs::create_dir_all(&secrets).expect("the store's directory is creatable");
    std::fs::write(secrets.join("keys.toml"), "[not-a-table]\n").expect("the store is writable");
    let full = doctor::run(&config, Depth::Full, &tools, &FakeMachine::healthy());
    let rows = asked(&full);
    assert_eq!(rows.len(), key::TOOLS.len(), "\n{}", full.render());
    for finding in &rows {
        assert_eq!(finding.outcome, Outcome::Fail, "{}", says(finding));
        assert!(
            says(finding).contains("could not be read") && says(finding).contains("keys.toml"),
            "the failure does not name the store: {}",
            says(finding)
        );
    }
    // One cause, one failure: the `linear` line is an unknown naming the same file, so the report has one thing to fix
    // rather than two sentences over one unreadable store.
    let linear = finding(&full, Check::Linear);
    assert_eq!(linear.outcome, Outcome::Unknown, "{}", says(linear));
    assert!(
        says(linear).contains("could not be read") && says(linear).contains("tool-key"),
        "the unmeasured linear line does not name the store or the line that reports it: {}",
        says(linear)
    );
}

/// The `org.holosmith.*` labels an image built by this binary carries, as `docker image inspect` answers them.
///
/// Built from a real `Expectation`, so the digest is the bytes of the test run's own artifact — the label a
/// rebuild at the same `git describe` would change (ADR-0057).
fn labels() -> BTreeMap<String, String> {
    // The product's own memoised digest of this process: the test binary is tens of megabytes and an unoptimised
    // SHA-256 is slow.
    let digest = images::own_digest().expect("the test binary is readable");
    let expectation = images::Expectation::of_digest(images::Kind::Base, &digest);
    BTreeMap::from([
        (images::LABEL_VERSION.to_string(), expectation.version),
        (images::LABEL_GIT_TAG.to_string(), expectation.git_tag),
        (images::LABEL_PI.to_string(), expectation.pi_version),
        (images::LABEL_BINARY.to_string(), expectation.binary),
    ])
}

#[test]
fn full_compares_the_configured_images_labels_with_this_binarys() {
    // The pi version is half the question: an image can run the pinned pi and still name another git tag, which is
    // the half the image label comparison covers (ADR-0057).
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-image-labels");
    let socket = dir.file("docker.sock");
    fake_daemon(&socket);
    let config = config(&dir, Some(format!("unix://{}", socket.display())));
    existing_data_root(&config);
    let tools = tools_with_real_git(&dir);

    // The image this binary builds: the pi agrees and the four labels say so, each by its own value.
    let built = FakeMachine {
        image_labels: Ok(Some(labels())),
        ..FakeMachine::healthy()
    };
    let report = doctor::run(&config, Depth::Full, &tools, &built);
    let image = finding(&report, Check::Image);
    assert_eq!(image.outcome, Outcome::Pass, "{}", says(image));
    for fact in [
        config.base_image.clone(),
        holosmith_cli::VERSION.to_string(),
        holosmith_cli::pins::pi_version().to_string(),
    ] {
        assert!(
            says(image).contains(&fact),
            "{fact} is not in the pass: {}",
            says(image)
        );
    }

    // The same image with another git tag: the pi check passes and the labels are what fails, naming both the value
    // the image carries and the one this binary would build.
    let mut mismatched = labels();
    mismatched.insert(
        images::LABEL_GIT_TAG.to_string(),
        "v0.0.0-not-this-release".to_string(),
    );
    let stale = FakeMachine {
        image_labels: Ok(Some(mismatched)),
        ..FakeMachine::healthy()
    };
    let report = doctor::run(&config, Depth::Full, &tools, &stale);
    let image = finding(&report, Check::Image);
    assert_eq!(image.outcome, Outcome::Fail, "{}", says(image));
    for fact in [
        "git-tag".to_string(),
        "v0.0.0-not-this-release".to_string(),
        "holosmith image build --base --force".to_string(),
    ] {
        assert!(
            says(image).contains(&fact),
            "the failure does not name {fact}: {}",
            says(image)
        );
    }

    // An image with no Holosmith labels at all is a pass with a remark: `pi-agent:local` is a supported machine,
    // and failing it would refuse one the spec allows.
    let report = doctor::run(&config, Depth::Full, &tools, &FakeMachine::healthy());
    let image = finding(&report, Check::Image);
    assert_eq!(image.outcome, Outcome::Pass, "{}", says(image));
    assert!(
        says(image).contains(holosmith_cli::pins::pi_version()),
        "{}",
        says(image)
    );
    assert!(
        says(image).contains("not built from this binary's Dockerfile"),
        "the pass does not say what it could not compare: {}",
        says(image)
    );

    // An image that answers a run and not an inspect is a machine problem, and it still costs a line: a label read
    // that failed silently would make a mismatched image a pass.
    let unreadable = FakeMachine {
        image_labels: Err("permission denied".to_string()),
        ..FakeMachine::healthy()
    };
    let report = doctor::run(&config, Depth::Full, &tools, &unreadable);
    let image = finding(&report, Check::Image);
    assert_eq!(image.outcome, Outcome::Fail, "{}", says(image));
    assert!(says(image).contains("permission denied"), "{}", says(image));

    // The daemon answering "there" to a run and "not there" to an inspect is a machine problem too, and it is not
    // the unlabelled pass: nothing about this image was compared.
    let vanished = FakeMachine {
        image_labels: Ok(None),
        ..FakeMachine::healthy()
    };
    let report = doctor::run(&config, Depth::Full, &tools, &vanished);
    let image = finding(&report, Check::Image);
    assert_eq!(image.outcome, Outcome::Fail, "{}", says(image));
    assert!(
        says(image).contains("was not there when its labels were read"),
        "{}",
        says(image)
    );
}

#[test]
fn the_report_is_the_preflights_sentences_and_not_a_second_copy() {
    let _serial = one_at_a_time();
    // The rule ADR-0028 and ADR-0054 share: what `serve` refuses with is the failing projection of what `doctor`
    // prints, so the two cannot drift.
    let dir = TempDir::new("doctor-projection");
    let config = config(&dir, Some("unix://absent.sock".to_string()));
    let tools = tools(&dir, "2.37.4");
    let report = preflight::report_with(&config, &tools.preflight);
    let complaints = preflight::check_with(&config, &tools.preflight);
    let failures: Vec<&Finding> = report
        .iter()
        .filter(|finding| finding.is_failure())
        .collect();
    assert_eq!(
        failures.len(),
        complaints.len(),
        "the complaints are not the report's failures"
    );
    for (finding, complaint) in failures.iter().zip(&complaints) {
        assert_eq!(complaint.check, finding.check);
        assert_eq!(complaint.sentence, finding.sentence);
    }
}

// --- the openssl finding (ADR-0071's D9) ---------------------------------------------------------

/// `--full` reports which `openssl` this machine's `PATH` resolves, and `--quick` does not ask at all.
///
/// Both halves are the decision: the check exists because a machine without `openssl` sends no notification, and it
/// is `--full`'s because `--quick` is the unit's `ExecStartPre` — a missing notification channel must not refuse a
/// boot. A test for one arm and not the other would let the check move between the two moments in silence.
#[test]
fn full_reports_openssl_and_quick_does_not_ask() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-openssl");
    let socket = dir.file("docker.sock");
    fake_daemon(&socket);
    let config = config(&dir, Some(format!("unix://{}", socket.display())));
    existing_data_root(&config);
    let tools = tools_with_real_git(&dir);

    let full = doctor::run(&config, Depth::Full, &tools, &FakeMachine::healthy());
    let openssl = finding(&full, Check::Openssl);
    assert_eq!(
        openssl.outcome,
        Outcome::Pass,
        "a machine with openssl did not pass: {}",
        openssl.sentence
    );
    assert!(
        openssl.sentence.contains("3.0.13 30 Jan 2024"),
        "the pass does not name the version the PATH resolves: {}",
        openssl.sentence
    );

    let quick = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    assert!(
        !quick
            .findings
            .iter()
            .any(|finding| finding.check == Check::Openssl),
        "--quick asked the notification channel's question, and that check is a boot's to refuse:\n{}",
        quick.render()
    );
}

/// A machine whose `openssl` cannot run fails that one finding, and the sentence names the program to install.
#[test]
fn openssl_that_cannot_run_is_a_failure_that_names_the_program() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-no-openssl");
    let socket = dir.file("docker.sock");
    fake_daemon(&socket);
    let config = config(&dir, Some(format!("unix://{}", socket.display())));
    existing_data_root(&config);
    let broken = dir.file("openssl-that-refuses");
    shim(
        &dir,
        "openssl-that-refuses",
        "case \"$1\" in\n  version) exit 1 ;;\n  *) exit 1 ;;\nesac",
    );
    let tools = Tools {
        preflight: preflight::Tools {
            openssl: broken.clone(),
            ..tools_with_real_git(&dir).preflight
        },
        ..tools_with_real_git(&dir)
    };

    let report = doctor::run(&config, Depth::Full, &tools, &FakeMachine::healthy());
    let openssl = finding(&report, Check::Openssl);
    assert_eq!(
        openssl.outcome,
        Outcome::Fail,
        "an `openssl` that exits non-zero passed: {}",
        openssl.sentence
    );
    assert!(
        openssl.sentence.contains(&broken.display().to_string()),
        "the failure does not name the program: {}",
        openssl.sentence
    );
    assert!(
        report.failed(),
        "a machine that cannot send a notification reported no failure at all"
    );
}

#[test]
fn dictation_is_absent_when_disabled_and_checks_the_model_when_enabled() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-dictation-model");
    let socket = dir.file("docker.sock");
    fake_daemon(&socket);
    let mut config = config(&dir, Some(format!("unix://{}", socket.display())));
    existing_data_root(&config);
    let tools = tools_with_real_git(&dir);

    // Disabled is the default and prints no dictation line at either depth.
    for depth in [Depth::Quick, Depth::Full] {
        let report = doctor::run(&config, depth, &tools, &FakeMachine::healthy());
        assert!(
            report
                .findings
                .iter()
                .all(|finding| finding.check != Check::Dictation),
            "disabled dictation printed a line at {depth}:\n{}",
            report.render()
        );
    }

    config.dictation.enabled = true;
    let model = config.dictation_model_path();
    let missing = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    let line = finding(&missing, Check::Dictation);
    assert_eq!(line.outcome, Outcome::Information, "{}", line.sentence);
    assert!(
        line.sentence.contains(&model.display().to_string()),
        "{}",
        line.sentence
    );
    assert!(
        line.sentence.contains("enabled = false"),
        "the missing-model sentence names no off switch: {}",
        line.sentence
    );
    assert!(!missing.failed(), "{}", missing.render());

    let full_missing = doctor::run(&config, Depth::Full, &tools, &FakeMachine::healthy());
    let model_line = nth(&full_missing, Check::Dictation, 0);
    assert_eq!(model_line.outcome, Outcome::Fail, "{}", model_line.sentence);
    assert!(
        model_line.sentence.contains(&model.display().to_string()),
        "{}",
        model_line.sentence
    );
    assert!(full_missing.failed());

    // A directory where the model file belongs is not a readable regular file.
    std::fs::create_dir_all(&model).expect("model directory is creatable");
    let unreadable = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    let line = finding(&unreadable, Check::Dictation);
    assert_eq!(line.outcome, Outcome::Information, "{}", line.sentence);
    assert!(
        line.sentence.contains(&model.display().to_string()),
        "{}",
        line.sentence
    );
    std::fs::remove_dir_all(&model).expect("model directory removed");

    dictation_model(&config, 7);
    let present = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    let line = finding(&present, Check::Dictation);
    assert_eq!(line.outcome, Outcome::Pass, "{}", line.sentence);
    assert!(
        line.sentence.contains(&model.display().to_string()),
        "{}",
        line.sentence
    );
    assert!(
        line.sentence.contains("7 bytes"),
        "the pass does not name the model size: {}",
        line.sentence
    );
}

#[test]
fn full_dictation_backend_matches_the_configured_gpu_or_reports_a_mismatch() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-dictation-backend");
    let socket = dir.file("docker.sock");
    fake_daemon(&socket);
    let mut config = config(&dir, Some(format!("unix://{}", socket.display())));
    existing_data_root(&config);
    config.dictation.enabled = true;
    dictation_model(&config, 5);
    let tools = tools_with_real_git(&dir);

    // Matching CPU backend: the model line passes and the backend line passes.
    config.control_listen = http_json_server("200 OK", r#"{"available":true,"backend":"cpu"}"#);
    let report = doctor::run(&config, Depth::Full, &tools, &FakeMachine::healthy());
    let backend = nth(&report, Check::Dictation, 1);
    assert_eq!(backend.outcome, Outcome::Pass, "{}", backend.sentence);
    assert!(backend.sentence.contains("cpu"), "{}", backend.sentence);

    // Vulkan configured, CPU observed: one failure naming the overlay, the target, the rebuild command and the
    // valid alternative `gpu = "off"`.
    config.dictation.gpu = DictationGpu::Vulkan;
    config.control_listen = http_json_server("200 OK", r#"{"available":true,"backend":"cpu"}"#);
    let report = doctor::run(&config, Depth::Full, &tools, &FakeMachine::healthy());
    let backend = nth(&report, Check::Dictation, 1);
    assert_eq!(backend.outcome, Outcome::Fail, "{}", backend.sentence);
    for needle in [
        "[dictation] gpu = \"vulkan\"",
        "compose.vulkan.yaml",
        "dictation-vulkan",
        "cpu",
        "docker compose -f compose.yaml -f compose.vulkan.yaml up -d --build dictation",
        "[dictation] gpu to \"off\"",
        "`docker compose up -d --build dictation`",
        "docker compose restart dictation",
    ] {
        assert!(
            backend.sentence.contains(needle),
            "the mismatch does not name {needle}: {}",
            backend.sentence
        );
    }
    let overlay_at = backend
        .sentence
        .find("compose.vulkan.yaml")
        .expect("the mismatch names the overlay");
    let target_at = backend
        .sentence
        .find("dictation-vulkan")
        .expect("the mismatch names the target");
    assert!(
        overlay_at < target_at,
        "the mismatch names the target before the overlay: {}",
        backend.sentence
    );
    assert!(
        !backend.sentence.contains("gpu to \"cpu\""),
        "the mismatch suggests an invalid gpu word: {}",
        backend.sentence
    );

    // Off configured, ROCm observed: the failure names the base CPU target, the observed backend, and the valid
    // alternative `gpu = "rocm"` with its overlay rebuild command.
    config.dictation.gpu = DictationGpu::Off;
    config.control_listen = http_json_server("200 OK", r#"{"available":true,"backend":"rocm"}"#);
    let report = doctor::run(&config, Depth::Full, &tools, &FakeMachine::healthy());
    let backend = nth(&report, Check::Dictation, 1);
    assert_eq!(backend.outcome, Outcome::Fail, "{}", backend.sentence);
    for needle in [
        "[dictation] gpu = \"off\"",
        "compose.yaml",
        "dictation",
        "rocm",
        "`docker compose up -d --build dictation`",
        "[dictation] gpu to \"rocm\"",
        "`docker compose -f compose.yaml -f compose.rocm.yaml up -d --build dictation`",
        "docker compose restart dictation",
    ] {
        assert!(
            backend.sentence.contains(needle),
            "the mismatch does not name {needle}: {}",
            backend.sentence
        );
    }
    assert!(
        !backend.sentence.contains("gpu to \"cpu\""),
        "the mismatch suggests an invalid gpu word: {}",
        backend.sentence
    );

    // Matching backend but unavailable: a failure naming the service failure and its log command.
    config.dictation.gpu = DictationGpu::Vulkan;
    config.control_listen = http_json_server("200 OK", r#"{"available":false,"backend":"vulkan"}"#);
    let report = doctor::run(&config, Depth::Full, &tools, &FakeMachine::healthy());
    let backend = nth(&report, Check::Dictation, 1);
    assert_eq!(backend.outcome, Outcome::Fail, "{}", backend.sentence);
    for needle in ["available: false", "docker compose logs dictation", "model"] {
        assert!(
            backend.sentence.contains(needle),
            "the unavailable line does not name {needle}: {}",
            backend.sentence
        );
    }

    // An unreachable loopback route is unknown, not a second failure.
    let port = TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
        .port();
    config.control_listen = format!("127.0.0.1:{port}")
        .parse()
        .expect("a loopback address");
    let report = doctor::run(&config, Depth::Full, &tools, &FakeMachine::healthy());
    let backend = nth(&report, Check::Dictation, 1);
    assert_eq!(backend.outcome, Outcome::Unknown, "{}", backend.sentence);
    assert!(
        backend.sentence.contains("not a verdict"),
        "{}",
        backend.sentence
    );

    // A route that is absent or answers a body that is not the status shape is also unknown.
    config.control_listen = http_json_server("404 Not Found", "{}");
    let report = doctor::run(&config, Depth::Full, &tools, &FakeMachine::healthy());
    let backend = nth(&report, Check::Dictation, 1);
    assert_eq!(backend.outcome, Outcome::Unknown, "{}", backend.sentence);
    config.control_listen = http_json_server("200 OK", r#"{"available":"yes"}"#);
    let report = doctor::run(&config, Depth::Full, &tools, &FakeMachine::healthy());
    let backend = nth(&report, Check::Dictation, 1);
    assert_eq!(backend.outcome, Outcome::Unknown, "{}", backend.sentence);
}
