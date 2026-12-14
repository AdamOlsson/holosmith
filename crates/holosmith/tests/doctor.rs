//! `doctor`: the machine's fitness, check by check (spec item 10 §1 and §7, V2).
//!
//! These tests drive `doctor::run` over a machine they build: `git`, `df` and `tailscale` are scripts the test
//! wrote (the `Tools` seam), systemd is a directory this test makes or leaves out, and the daemon questions are a
//! [`Machine`] literal. That is the same discipline `tests/preflight.rs` established — a check about the host
//! cannot be tested against the host — and it is why these tests do not care which git version, Tailscale state
//! or free space the machine running them has.
//!
//! Two of the checks are *measurements* rather than questions, and they are driven for real: the merge trial runs
//! a genuine `git` over a throwaway repository it creates and removes, and the port check binds real sockets. A
//! fake for either would prove nothing about V2 or about `ExecStartPre`.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use holosmith::clock;
use holosmith::config::{Config, Role};
use holosmith::db::{self, Database, OpenOptions};
use holosmith::doctor::{self, Depth, Machine, Report, Tools};
use holosmith::images;
use holosmith::key;
use holosmith::preflight::{self, Check, Finding, Outcome};
use holosmith::selftest;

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

/// A `tailscale` shim answering `body` — one arm of `tailscale status --json`.
fn tailscale_shim(dir: &TempDir, body: &str) -> PathBuf {
    shim(dir, "tailscale", body)
}

/// The tools a test built: git 2.43 (or `version`), 480 GB free, a logged-in Tailscale and no systemd.
fn tools(dir: &TempDir, version: &str) -> Tools {
    Tools {
        preflight: preflight::Tools {
            git: git_shim(dir, version),
            df: df_shim(dir, 480_000_000),
            du: PathBuf::from("du"),
            tailscale: PathBuf::from("tailscale"),
            openssl: openssl_shim(dir, "3.0.13 30 Jan 2024"),
        },
        tailscale: tailscale_shim(dir, "echo '{\"BackendState\":\"Running\"}'"),
        systemd: dir.file("no-systemd-here"),
        // The config file, the release tree and the unit are the *caller's* install tree: a test that left these
        // at the machine's defaults would read this machine's `<root>/config.toml`, `/opt/holosmith` and
        // `/etc/systemd/system/holosmith.service` — which is the one thing every `Tools` field here exists to
        // prevent. It is also what makes `perms` a test of the tree the test made: `<root>` is 0700 and owned by
        // the service user on a machine that has deployed for real, so a default left in place fails every arm
        // that expects a clean machine.
        config_path: dir.file("config.toml"),
        release_root: dir.file("opt/holosmith"),
        unit_path: dir.file("etc/systemd/system/holosmith.service"),
    }
}

/// The same tools, but with the machine's own `git` — for the arms whose subject *is* a real trial.
fn tools_with_real_git(dir: &TempDir) -> Tools {
    Tools {
        preflight: preflight::Tools {
            git: PathBuf::from("git"),
            df: df_shim(dir, 480_000_000),
            du: PathBuf::from("du"),
            tailscale: PathBuf::from("tailscale"),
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

/// The data root a deploy leaves: present, with the mode `server deploy` writes.
///
/// Every check that takes an existing data root needs it to be the mode `perms` expects — a directory made by
/// `create_dir_all` is 0775 under a permissive umask, which is a wrong mode and would make the modes check a failure
/// in tests whose subject is something else.
fn deployed_data_root(config: &Config) {
    std::fs::create_dir_all(&config.data_root).expect("the data root is creatable");
    std::fs::set_permissions(&config.data_root, std::fs::Permissions::from_mode(0o755))
        .expect("the data root's mode is settable");
}

/// A daemon that answers every `GET /_ping` the way a real one does, and how many it answered.
///
/// Unlike `tests/preflight.rs`'s one-shot socket, this one keeps listening: a `doctor` run asks once, and these
/// tests drive more than one run over the same machine (a quick run and a full one, three Tailscale arms), so a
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
            running: vec!["hs_egress", "hs_key", "hs_mcp"],
            image_pi: Ok(holosmith::pins::pi_version().to_string()),
            image_labels: Ok(Some(BTreeMap::new())),
            selftest: selftest::Outcome::Passed,
            // A machine whose projects carry no recipe is the common one, and no image question is asked for it.
            image_exists: false,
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
}

/// The finding whose check is `check`.
fn finding(report: &Report, check: Check) -> &Finding {
    report
        .findings
        .iter()
        .find(|finding| finding.check == check)
        .unwrap_or_else(|| panic!("no {check} finding in:\n{}", report.render()))
}

/// The `nth` finding whose check is `check` — the three proxies.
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
    let mut config = config(&dir, Some(format!("unix://{}", socket.display())));
    // A data root that exists is what `df`, the schema check and the modes check are about; the checks create
    // nothing. Its mode is the one `server deploy` writes, because `perms` reads it.
    deployed_data_root(&config);
    config.role = Role::Server;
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
            "systemd",
            "docker",
            "git",
            "merge",
            "disk",
            "tailscale",
            "ports",
            "database",
            "release",
            "perms",
            // The archive last, and a pass: it is a fact about the data root, not a boot question.
            "archive"
        ],
        "the quick list is not the spec's list, in the spec's order:\n{}",
        report.render()
    );
    for check in [
        Check::Docker,
        Check::Git,
        Check::Merge,
        Check::Disk,
        Check::Tailscale,
        Check::Database,
        Check::Perms,
    ] {
        assert_eq!(
            finding(&report, check).outcome,
            Outcome::Pass,
            "{} did not pass: {}",
            check,
            says(finding(&report, check))
        );
    }
    // The one honest line on a machine that has no systemd: not a failure (`serve` by hand is supported), and
    // not a pass either (a deploy needs it) — ADR-0054.
    assert_eq!(finding(&report, Check::Systemd).outcome, Outcome::Unknown);
    // Port 0 is the kernel's, so the port check is the "nothing to hold" arm rather than a pass to be proud of;
    // the held-port arm is `a_held_port_is_a_failure_before_a_start_and_the_machine_serving_after_one`.
    assert_eq!(nth(&report, Check::Ports, 0).outcome, Outcome::Pass);
    // The release arm on a machine that has been deployed by nothing: no unit, no tree, so there is no fact about
    // what is live — `unknown`, which does not fail a boot (the four arms are the next test's).
    assert_eq!(
        finding(&report, Check::Release).outcome,
        Outcome::Unknown,
        "{}",
        says(finding(&report, Check::Release))
    );
    assert_eq!(
        report.render().lines().last(),
        Some("doctor: 11 findings: 9 pass, 0 fail, 2 unknown, 0 info"),
        "the tally is not one line of the report"
    );
}

/// One line per project saying which image its sessions run, sorted by name, and **never** a failure — the
/// acceptance's three arms over a fixture projects root, through the report's own shape rather than the arms'
/// ([`holosmith::doctor`]'s unit test is that half).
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
    let mut config = config(&dir, Some(format!("unix://{}", socket.display())));
    config.role = Role::Server;
    deployed_data_root(&config);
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
                .join(holosmith::projectimage::DEFAULT_RECIPE),
            recipe,
        )
        .expect("the recipe is writable");
    }
    std::fs::create_dir_all(
        projects
            .join(holosmith::worktree::WORKTREES)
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
        tally.ends_with("15 findings: 9 pass, 0 fail, 2 unknown, 4 info"),
        "the tally does not count the four informations: {tally}"
    );
    assert!(
        !report.render().contains(holosmith::worktree::WORKTREES),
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

/// The root whose release tree and unit a test's `Tools` describe.
///
/// It is the field itself: `release_root` is what `releases/` and `current` hang off, so the root a unit's
/// `ExecStart` spells is exactly that path, and the unit text below and `Release::at` agree on one spelling.
fn root_of(tools: &doctor::Tools) -> holosmith::paths::Root {
    holosmith::paths::Root::resolve(
        Some(tools.release_root.clone()),
        Some(tools.config_path.clone()),
    )
}

/// The unit `scripts/deploy.sh` installs, from the template it renders — the shipped file, substituted the three ways
/// that script substitutes it, so what this test hands `doctor` is the unit a deploy writes rather than a second
/// spelling of it.
fn unit_text(exe: &Path, role: Role, root: &holosmith::paths::Root) -> String {
    let template = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scripts/deploy/holosmith.service.in"
    ))
    .expect("the unit template ships beside the script that renders it");
    let role = match role {
        Role::Hub => "hub",
        Role::Server => "server",
        Role::Both => "both",
    };
    template
        .replace("@ROLE@", role)
        .replace("@EXEC@", &exe.display().to_string())
        .replace("@CONFIG@", &root.config_file().display().to_string())
}

#[test]
fn the_release_line_reports_the_resolved_path_and_the_symlink_s_health() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-release");
    let socket = dir.file("docker.sock");
    fake_daemon(&socket);
    let config = config(&dir, Some(format!("unix://{}", socket.display())));
    let tools = tools_with_real_git(&dir);
    let release = holosmith::release::Release::at(&tools.release_root);
    let unit = tools.unit_path.clone();
    std::fs::create_dir_all(unit.parent().expect("a parent")).expect("the unit's directory");
    let through = unit_text(
        &release.current().join(holosmith::release::BINARY),
        Role::Server,
        &root_of(&tools),
    );
    std::fs::write(&unit, through.as_bytes()).expect("the unit is writable");

    // 1. A healthy tree: the pass the acceptance asks for, naming the tag and the **resolved** path.
    std::fs::create_dir_all(release.dir_of("v1")).expect("the release directory");
    std::fs::write(release.binary("v1"), b"#!/bin/sh\nexit 0\n").expect("the binary");
    std::os::unix::fs::symlink("releases/v1", release.current()).expect("the link");
    let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    let healthy = finding(&report, Check::Release);
    assert_eq!(healthy.outcome, Outcome::Pass, "{}", healthy.sentence);
    assert!(
        healthy.sentence.contains("releases/v1") && healthy.sentence.contains("current"),
        "the pass does not name the release and the link: {}",
        healthy.sentence
    );
    assert!(
        healthy.sentence.contains("ExecStart"),
        "the pass does not say what systemd runs: {}",
        healthy.sentence
    );
    // The unit was written through the same root the tree hangs off, so this is the *through* pass and not the
    // "a switch takes effect when the unit is written again" arm — the two differ by one path segment, which is
    // exactly how a `release_root` pointing at `<root>/releases` hid here while the gate's own doctor case failed.
    assert!(
        healthy
            .sentence
            .contains("the release systemd starts is the one `current` names"),
        "the pass is not the through arm: {}",
        healthy.sentence
    );

    // 2. The link names a directory that is gone, and the unit executes through it: systemd cannot start this
    // machine, so the check fails — and names the release that does exist, so the sentence is a fix.
    std::fs::remove_file(release.current()).expect("the link is removable");
    std::os::unix::fs::symlink("releases/gone", release.current()).expect("the link");
    let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    let dangling = finding(&report, Check::Release);
    assert_eq!(dangling.outcome, Outcome::Fail, "{}", dangling.sentence);
    for needle in ["releases/gone", "ExecStart", "ln -sfn releases/v1"] {
        assert!(
            dangling.sentence.contains(needle),
            "the failure does not say {needle:?}: {}",
            dangling.sentence
        );
    }

    // 3. `current` is not a symlink at all: the layout is a link, and the unit executes through what is there.
    std::fs::remove_file(release.current()).expect("the link is removable");
    std::fs::write(release.current(), b"").expect("a plain file");
    let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    let plain = finding(&report, Check::Release);
    assert_eq!(plain.outcome, Outcome::Fail, "{}", plain.sentence);
    assert!(
        plain.sentence.contains("not a symlink"),
        "the failure does not name the shape: {}",
        plain.sentence
    );
    std::fs::remove_file(release.current()).expect("the file is removable");

    // 3b. A *directory* named `current`: the same failure, and the remedy has to remove it first — `ln -sfn` refuses
    // a directory, and "one actionable line per failure" means the line is the command that works.
    std::fs::create_dir_all(release.current()).expect("a directory named current");
    let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    let directory = finding(&report, Check::Release);
    assert_eq!(directory.outcome, Outcome::Fail, "{}", directory.sentence);
    assert!(
        directory.sentence.contains("is a directory") && directory.sentence.contains("rm -rf"),
        "the failure's remedy is not the command that replaces a directory: {}",
        directory.sentence
    );
    std::fs::remove_dir_all(release.current()).expect("the directory is removable");

    // 4. The same broken tree on a machine whose unit names a plain binary: nothing here is executed, so the broken
    // link is a remark and not a refusal — the first deploy of every machine is exactly this state.
    std::fs::write(
        &unit,
        unit_text(
            Path::new("/usr/local/bin/holosmith"),
            Role::Server,
            &root_of(&tools),
        ),
    )
    .expect("the unit is writable");
    let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    let remark = finding(&report, Check::Release);
    assert_eq!(remark.outcome, Outcome::Pass, "{}", remark.sentence);
    assert!(
        remark.sentence.contains("/usr/local/bin/holosmith")
            && remark.sentence.contains("does not execute"),
        "the pass does not say what the unit runs instead: {}",
        remark.sentence
    );
}

#[test]
fn a_held_port_is_a_failure_before_a_start_and_the_machine_serving_after_one() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-ports");
    let socket = dir.file("docker.sock");
    // Both runs need the daemon; whether it answered is `a_clean_machine...`'s assertion.
    let _answered = fake_daemon(&socket);
    let mut config = config(&dir, Some(format!("unix://{}", socket.display())));
    config.role = Role::Server;
    deployed_data_root(&config);
    let tools = Tools {
        preflight: preflight::Tools {
            git: PathBuf::from("git"),
            df: df_shim(&dir, 480_000_000),
            du: PathBuf::from("du"),
            tailscale: PathBuf::from("tailscale"),
            openssl: openssl_shim(&dir, "3.0.13 30 Jan 2024"),
        },
        ..tools(&dir, "2.43.0")
    };

    // `ExecStartPre`'s moment: something holds the control port and this machine is not serving, so a start
    // would fail to bind.
    let held = TcpListener::bind("127.0.0.1:0").expect("a port is bindable");
    let listen = held.local_addr().expect("the bound address is known");
    config.control_listen = listen;
    let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    let port = nth(&report, Check::Ports, 0);
    assert_eq!(port.outcome, Outcome::Fail, "{}", says(port));
    assert!(says(port).contains("in use"), "{}", says(port));
    assert!(report.failed(), "a held port before a start is a failure");
    drop(held);

    // Item 10 §7's moment: the same port held by a listener whose `/api/health` answers 200 is the machine
    // serving, which is a pass — otherwise a healthy server could never run `doctor --full`.
    let serving = TcpListener::bind(listen).expect("the port is bindable again");
    serving
        .set_nonblocking(true)
        .expect("the listener can stop blocking");
    let answered_health = Arc::new(AtomicBool::new(false));
    let stop = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&answered_health);
    let seen_stop = Arc::clone(&stop);
    let thread = std::thread::spawn(move || {
        // The listener stays up for the whole run: `--full` asks it, and then binds the port itself to find it
        // held. A server that answered once and left would make the port free, which is the other arm.
        while !seen_stop.load(Ordering::SeqCst) {
            match serving.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let mut request = [0_u8; 512];
                    let _ = stream.read(&mut request);
                    // The payload, not a bare 200: the reader parses it, so `{}` would be "a port
                    // somebody else holds" rather than this machine serving.
                    let body = r#"{"name":"holosmith","version":"verify","role":"server","uptime_s":0,"machine_name":"local","draining":false}"#;
                    let answer = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(answer.as_bytes());
                    seen.store(true, Ordering::SeqCst);
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });
    let report = doctor::run(&config, Depth::Full, &tools, &FakeMachine::healthy());
    stop.store(true, Ordering::SeqCst);
    thread.join().expect("the answering thread finishes");
    assert!(
        answered_health.load(Ordering::SeqCst),
        "the health endpoint was never asked"
    );
    assert!(
        !report.failed(),
        "a serving machine failed:\n{}",
        report.render()
    );
    let port = nth(&report, Check::Ports, 0);
    assert_eq!(port.outcome, Outcome::Pass, "{}", says(port));
    assert!(
        says(port).contains("/api/health"),
        "the pass does not say how it knew: {}",
        says(port)
    );
}

#[test]
fn a_docker_that_does_not_answer_is_one_failure_and_the_rest_still_prints() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-no-daemon");
    let mut config = config(
        &dir,
        Some(format!("unix://{}", dir.file("absent.sock").display())),
    );
    config.role = Role::Server;
    deployed_data_root(&config);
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
    for check in [Check::Git, Check::Disk, Check::Ports, Check::Database] {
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
    let mut config = config(&dir, Some(format!("unix://{}", socket.display())));
    config.role = Role::Server;
    deployed_data_root(&config);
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
    let mut config = config(&dir, Some(format!("unix://{}", socket.display())));
    config.role = Role::Server;
    deployed_data_root(&config);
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
fn tailscales_three_arms_are_measured() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-tailscale");
    let socket = dir.file("docker.sock");
    fake_daemon(&socket);
    let mut config = config(&dir, Some(format!("unix://{}", socket.display())));
    config.role = Role::Server;
    deployed_data_root(&config);

    let arms = [
        ("echo '{\"BackendState\":\"Running\"}'", Outcome::Pass),
        ("echo '{\"BackendState\":\"NeedsLogin\"}'", Outcome::Fail),
        (
            "echo 'failed to connect to local tailscaled' >&2; exit 1",
            Outcome::Unknown,
        ),
    ];
    for (index, (body, expected)) in arms.iter().enumerate() {
        // The base tools are built first and the shim written after: a struct update expression's evaluation
        // order is not something a test's subject should depend on.
        let mut tools = tools(&dir, "2.43.0");
        tools.tailscale = tailscale_shim(&dir, body);
        let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
        let finding = finding(&report, Check::Tailscale);
        assert_eq!(
            finding.outcome,
            *expected,
            "arm {index} was not {expected}: {}",
            says(finding)
        );
        match expected {
            Outcome::Fail => assert!(
                says(finding).contains("tailscale up"),
                "the logged-out arm names no fix: {}",
                says(finding)
            ),
            Outcome::Unknown => assert!(
                says(finding).contains("daemon did not answer"),
                "the unmeasured arm does not say what was missing: {}",
                says(finding)
            ),
            Outcome::Pass => {}
            // The three tailscale arms are pass, fail and unknown: an information is not one of them.
            Outcome::Information => panic!("the tailscale check answered an information"),
        }
    }
}

#[test]
fn systemd_is_a_pass_where_it_is_there_and_unknown_where_it_is_not() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-systemd");
    let socket = dir.file("docker.sock");
    fake_daemon(&socket);
    let mut config = config(&dir, Some(format!("unix://{}", socket.display())));
    config.role = Role::Server;
    deployed_data_root(&config);
    let present = dir.file("run-systemd-system");
    std::fs::create_dir_all(&present).expect("the scratch directory is creatable");
    let mut tools = tools_with_real_git(&dir);
    tools.systemd = present;
    let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    assert_eq!(finding(&report, Check::Systemd).outcome, Outcome::Pass);
    assert!(!report.failed(), "systemd alone must not fail a machine");
}

#[test]
fn a_newer_database_is_the_one_failure_that_keeps_adr_0047s_promise() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-database");
    let socket = dir.file("docker.sock");
    fake_daemon(&socket);
    let mut config = config(&dir, Some(format!("unix://{}", socket.display())));
    config.role = Role::Server;
    config.data_root = dir.file("data");
    deployed_data_root(&config);
    let tools = tools(&dir, "2.43.0");

    // No file: a machine that never served, which is not a finding.
    let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    let database = finding(&report, Check::Database);
    assert_eq!(database.outcome, Outcome::Pass, "{}", says(database));
    assert!(says(database).contains("no database"), "{}", says(database));

    // This release's schema: the state a serving machine is in.
    let path = config.data_root.join(db::DATABASE_FILE);
    {
        let database = Database::open(&path, OpenOptions::default(), clock::unix_now())
            .expect("the scratch database opens");
        assert_eq!(database.schema_version(), holosmith::schema::SCHEMA_VERSION);
    }
    let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    assert_eq!(finding(&report, Check::Database).outcome, Outcome::Pass);

    // A release from the future: `serve` warns and carries on, `doctor` refuses — and reading it must not have
    // migrated anything (the row is still 99 afterwards).
    let connection = rusqlite::Connection::open(&path).expect("the scratch database reopens");
    connection
        .execute(
            "INSERT INTO schema_version (version, name, applied_at) VALUES (99, 'from-the-future', 0)",
            [],
        )
        .expect("the future row is writable");
    drop(connection);
    let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    let database = finding(&report, Check::Database);
    assert_eq!(database.outcome, Outcome::Fail);
    assert!(
        says(database).contains("doctor") && says(database).contains("restore"),
        "the sentence is not the one `serve` warns with: {}",
        says(database)
    );
    assert_eq!(
        db::recorded_without_migrating(&path).expect("the file is readable"),
        Some(99),
        "the doctor migrated the database it was asked to refuse"
    );

    // The other two arms. A database behind this release is a *pass* — the next start migrates it, and forward-only
    // migrations are what make that safe — and a file that is not a SQLite database at all is a failure, because
    // `serve` cannot open it either and `unknown` would hide the one thing to fix.
    let connection = rusqlite::Connection::open(&path).expect("the scratch database reopens");
    connection
        .execute("DELETE FROM schema_version", [])
        .expect("the version rows are deletable");
    drop(connection);
    let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    let database = finding(&report, Check::Database);
    assert_eq!(database.outcome, Outcome::Pass, "{}", says(database));
    assert!(
        says(database).contains("migrates it"),
        "an older database does not say the next start migrates it: {}",
        says(database)
    );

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
fn a_hub_reports_no_docker_git_or_merge_finding() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-hub");
    let mut config = config(&dir, Some("ssh://adam@host".to_string()));
    config.role = Role::Hub;
    let report = doctor::run(
        &config,
        Depth::Quick,
        &tools(&dir, "2.37.4"),
        &FakeMachine::healthy(),
    );
    // Item 10 §6: `hub deploy` runs step 1 "without the Docker and git checks", and an `ssh://` daemon — which is
    // a complaint for a server — is not even asked about here.
    for check in [Check::Docker, Check::Git, Check::Merge] {
        assert!(
            !report.findings.iter().any(|finding| finding.check == check),
            "a hub was asked the {} question:\n{}",
            check,
            report.render()
        );
    }
    for check in [Check::Disk, Check::Tailscale, Check::Ports, Check::Database] {
        finding(&report, check);
    }
    assert!(
        !report.failed(),
        "a hub's list failed on a check it does not have:\n{}",
        report.render()
    );

    // `--full` on a hub still prints the container questions and cannot measure any of them (item 10 §6 runs step 7
    // here too), and the sentence must name the *hub* rather than a `docker` line the report does not contain.
    let report = doctor::run(
        &config,
        Depth::Full,
        &tools(&dir, "2.37.4"),
        &FakeMachine::healthy(),
    );
    for check in [Check::Network, Check::Proxy, Check::Image] {
        let finding = finding(&report, check);
        assert_eq!(finding.outcome, Outcome::Unknown, "{}", says(finding));
        assert!(
            says(finding).contains("a hub runs no sessions"),
            "{} blames a check the report does not have: {}",
            check,
            says(finding)
        );
    }
}

#[test]
fn full_adds_the_self_test_the_proxies_and_the_image() {
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-full");
    let socket = dir.file("docker.sock");
    fake_daemon(&socket);
    let mut config = config(&dir, Some(format!("unix://{}", socket.display())));
    config.role = Role::Server;
    deployed_data_root(&config);
    let tools = tools_with_real_git(&dir);

    let report = doctor::run(&config, Depth::Full, &tools, &FakeMachine::healthy());
    assert!(
        !report.failed(),
        "a healthy full run failed:\n{}",
        report.render()
    );
    for check in [Check::Network, Check::Proxy, Check::Image] {
        assert_eq!(
            finding(&report, check).outcome,
            Outcome::Pass,
            "{} did not pass: {}",
            check,
            says(finding(&report, check))
        );
    }
    assert!(
        says(finding(&report, Check::Image)).contains(holosmith::pins::pi_version()),
        "the image pass does not name the pinned version: {}",
        says(finding(&report, Check::Image))
    );
    // Every proxy, by name — one line each, because `hs_egress`, `hs_key` and `hs_mcp` are three different facts
    // about the machine.
    assert!(says(nth(&report, Check::Proxy, 0)).contains("hs_egress"));
    assert!(says(nth(&report, Check::Proxy, 1)).contains("hs_key"));
    assert!(says(nth(&report, Check::Proxy, 2)).contains("hs_mcp"));
    assert!(
        says(nth(&report, Check::Proxy, 2)).contains(holosmith::mcpproxy::MCP_PROXY_ALIAS),
        "the MCP proxy's line does not name the alias a session resolves it by"
    );
    assert_eq!(report.render().matches("proxy: pass:").count(), 3);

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
    config.role = Role::Server;
    deployed_data_root(&config);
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
            holosmith::mcpproxy::no_key_sentence(tool.id)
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
    config.linear.mcp = holosmith::config::LinearMcp::Write;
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
    // the half `server deploy`'s step 3 compares (ADR-0057).
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-image-labels");
    let socket = dir.file("docker.sock");
    fake_daemon(&socket);
    let mut config = config(&dir, Some(format!("unix://{}", socket.display())));
    config.role = Role::Server;
    deployed_data_root(&config);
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
        holosmith::VERSION.to_string(),
        holosmith::pins::pi_version().to_string(),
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
        "holosmith image build --product".to_string(),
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
        says(image).contains(holosmith::pins::pi_version()),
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
    let mut config = config(&dir, Some("unix://absent.sock".to_string()));
    config.role = Role::Server;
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

#[test]
fn the_installed_paths_modes_and_owners_are_one_finding() {
    // One check for the whole tree, because that is how an operator fixes it: the first offender's sentence carries
    // the path, both numbers and the command, and a `Finding` is one check and one sentence.
    let _serial = one_at_a_time();
    let dir = TempDir::new("doctor-perms");
    let socket = dir.file("docker.sock");
    let _answered = fake_daemon(&socket);
    let mut config = config(&dir, Some(format!("unix://{}", socket.display())));
    config.role = Role::Server;
    let tools = tools_with_real_git(&dir);
    let secrets = config.data_root.join(key::SECRETS_DIR);
    std::fs::create_dir_all(&secrets).expect("the secrets directory is creatable");
    std::fs::set_permissions(&config.data_root, std::fs::Permissions::from_mode(0o755))
        .expect("the data root's mode is settable");
    std::fs::set_permissions(&secrets, std::fs::Permissions::from_mode(0o700))
        .expect("the secrets directory's mode is settable");
    let key_file = secrets.join(key::KEYS_FILE);
    std::fs::write(&key_file, "").expect("the installed file is writable");
    std::fs::set_permissions(&key_file, std::fs::Permissions::from_mode(0o600))
        .expect("the installed file's mode is settable");

    let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    let perms = finding(&report, Check::Perms);
    assert_eq!(perms.outcome, Outcome::Pass, "{}", says(perms));
    // A path the deploy has not written yet is not a wrong mode, and the pass says which ones it did not find.
    assert!(says(perms).contains("not there yet"), "{}", says(perms));
    assert!(
        says(perms).contains(&tools.config_path.display().to_string()),
        "the pass does not say {} is not there yet: {}",
        tools.config_path.display(),
        says(perms)
    );

    // The config file exists and is right: the pass names no absence, which is what makes the arm above an absence
    // arm rather than a sentence that always says it. (The admin socket's directory is no longer one of these
    // paths: `serve` creates it under the data root when it binds, ADR-0086.)
    std::fs::create_dir_all(
        tools
            .config_path
            .parent()
            .expect("the config file has a parent"),
    )
    .expect("the root is creatable");
    std::fs::write(&tools.config_path, "").expect("the installed path is writable");
    std::fs::set_permissions(&tools.config_path, std::fs::Permissions::from_mode(0o644))
        .expect("the installed path's mode is settable");
    let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    let perms = finding(&report, Check::Perms);
    assert_eq!(perms.outcome, Outcome::Pass, "{}", says(perms));
    assert!(
        !says(perms).contains("not there yet"),
        "a complete tree still names an absence: {}",
        says(perms)
    );

    // One wrong mode: a failure naming the path, both modes and the fix — and the only failure on this machine.
    std::fs::set_permissions(&secrets, std::fs::Permissions::from_mode(0o755))
        .expect("the secrets directory's mode is settable");
    let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    let perms = finding(&report, Check::Perms);
    assert_eq!(perms.outcome, Outcome::Fail, "{}", says(perms));
    for fact in [
        "0755".to_string(),
        "0700".to_string(),
        format!("chmod 0700 {}", secrets.display()),
    ] {
        assert!(
            says(perms).contains(&fact),
            "the failure does not carry {fact}: {}",
            says(perms)
        );
    }
    assert_eq!(
        report.failures().count(),
        1,
        "one wrong mode was reported as more than one failure:\n{}",
        report.render()
    );

    // The same finding on a path *outside* the data root: without `Tools`' fields this arm would read a machine's own
    // tree and pass over a tree it never looked at.
    std::fs::set_permissions(&secrets, std::fs::Permissions::from_mode(0o700))
        .expect("the secrets directory's mode is settable");
    std::fs::set_permissions(&tools.config_path, std::fs::Permissions::from_mode(0o755))
        .expect("the config file's mode is settable");
    let report = doctor::run(&config, Depth::Quick, &tools, &FakeMachine::healthy());
    let perms = finding(&report, Check::Perms);
    assert_eq!(perms.outcome, Outcome::Fail, "{}", says(perms));
    assert!(
        says(perms).contains(&tools.config_path.display().to_string()),
        "the failure does not name the config file: {}",
        says(perms)
    );
    std::fs::set_permissions(&tools.config_path, std::fs::Permissions::from_mode(0o644))
        .expect("the config file's mode is settable");

    // A machine that has not deployed: no tree, so not a verdict about modes — the third answer, not a failure.
    let mut missing = config.clone();
    missing.data_root = dir.file("no-data-root");
    let report = doctor::run(&missing, Depth::Quick, &tools, &FakeMachine::healthy());
    let perms = finding(&report, Check::Perms);
    assert_eq!(perms.outcome, Outcome::Unknown, "{}", says(perms));
    assert!(
        says(perms).contains("not there yet"),
        "the unknown answer does not say what is missing: {}",
        says(perms)
    );
    assert!(
        !report.failed(),
        "a machine that has not deployed failed `doctor`:\n{}",
        report.render()
    );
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
    let mut config = config(&dir, Some(format!("unix://{}", socket.display())));
    config.role = Role::Server;
    deployed_data_root(&config);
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
    let mut config = config(&dir, Some(format!("unix://{}", socket.display())));
    config.role = Role::Server;
    deployed_data_root(&config);
    let broken = dir.file("openssl-that-refuses");
    shim(
        &dir,
        "openssl-that-refuses",
        "case \"$1\" in\n  version) exit 1 ;;\n  *) exit 1 ;;\nesac",
    );
    let tools = Tools {
        preflight: preflight::Tools {
            tailscale: PathBuf::from("tailscale"),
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
