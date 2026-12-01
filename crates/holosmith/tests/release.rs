//! The release tree as its **readers** see it: `releases/<tag>/`, `current`, and the unit's `ExecStart`.
//!
//! The tree's writer is `scripts/deploy.sh` — its release and switch phases are the only code that puts a binary under
//! `releases/<tag>` or points `current` at one — so what is measured here is the half this crate still owns: which
//! release is live ([`Release::live`]), what `current` names ([`Release::tag_of`]), what the unit executes
//! ([`release::unit_executable`]), and which release a running file came out of ([`release::running_tag`]). `doctor`'s
//! release finding and `holosmith version`'s `release` line are the two callers, and both of them are readers.
//!
//! No daemon, no database and no process beyond one `version` child: this is a module of directories and one symlink.

use std::path::Path;

use holosmith::paths::Root;
use holosmith::release::{self, Release};

mod support;
use support::TempDir;

/// A tree holding one release: `<root>/opt/holosmith/releases/v1/holosmith`, written the way a deploy's release
/// phase writes it — a binary and the digest beside it — and `current` pointing at it relatively.
fn tree(dir: &TempDir) -> Release {
    let release = Release::at(dir.file("opt/holosmith"));
    let release_dir = release.dir_of("v1");
    std::fs::create_dir_all(&release_dir).expect("the release directory is creatable");
    std::fs::write(release.binary("v1"), b"#!/bin/sh\nexit 0\n").expect("the release's binary");
    std::fs::write(
        release_dir.join(release::DIGEST),
        format!("{}  {}\n", "0".repeat(64), release::BINARY),
    )
    .expect("the release's digest");
    std::os::unix::fs::symlink(Path::new(release::RELEASES).join("v1"), release.current())
        .expect("the link is created");
    release
}

/// The unit a deploy installs, from the template `scripts/deploy.sh` renders: the shipped file, substituted the three
/// ways that script substitutes it. Reading the template rather than spelling a unit here is what makes the assertion
/// "the unit systemd runs is the one this reader reads" about the deploy's own bytes.
fn unit_text(exe: &Path, root: &Root) -> String {
    let template = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scripts/deploy/holosmith.service.in"
    ))
    .expect("the unit template ships beside the script that renders it");
    template
        .replace("@ROLE@", "server")
        .replace("@EXEC@", &exe.display().to_string())
        .replace("@CONFIG@", &root.config_file().display().to_string())
}

#[test]
fn live_is_none_until_the_link_names_a_binary() {
    let dir = TempDir::new("release-live");
    let release = Release::at(dir.file("opt/holosmith"));
    assert_eq!(release.live(), None, "an empty tree has no live binary");
    std::fs::create_dir_all(release.dir_of("v1")).expect("the release directory is creatable");
    std::os::unix::fs::symlink(Path::new(release::RELEASES).join("v1"), release.current())
        .expect("the link is created");
    assert_eq!(
        release.live(),
        None,
        "a link to a directory with no binary is not a live release"
    );
    std::fs::write(release.binary("v1"), b"#!/bin/sh\nexit 0\n").expect("the binary is writable");
    assert_eq!(
        release.live(),
        Some(release.current().join(release::BINARY)),
        "systemd runs the path *through* the link, not the directory it resolves to"
    );
}

#[test]
fn the_link_is_read_back_as_the_release_it_names() {
    let dir = TempDir::new("release-tag");
    let release = tree(&dir);
    let link = release.link().expect("the tree is live");
    assert_eq!(link, Path::new(release::RELEASES).join("v1"));
    assert_eq!(
        release.tag_of(&link),
        Some("v1".to_string()),
        "a relative link target is one of this tree's releases"
    );
    // An operator's absolute link, and a target that is not a release directory at all.
    assert_eq!(
        release.tag_of(&release.root().join(&link)),
        Some("v1".to_string())
    );
    assert_eq!(release.tag_of(Path::new("/usr/local/bin/holosmith")), None);
    assert_eq!(release.tag_of(Path::new("releases/a b")), None);
}

#[test]
fn the_unit_names_the_path_through_current_and_this_reader_reads_it_back() {
    // The template's `ExecStart=` and this reader are one fact read twice: `doctor`'s release finding asks
    // [`release::unit_executable`] what systemd runs, so a template that drifted from the shape would make the finding
    // read a program nobody installs.
    let dir = TempDir::new("release-unit");
    let release = tree(&dir);
    let exe = release.live().expect("the tree is live");
    let root = Root::resolve(
        Some(dir.path().to_path_buf()),
        Some(dir.file("holosmith.toml")),
    );
    let unit = unit_text(&exe, &root);
    assert!(
        unit.contains(&format!("ExecStart={} serve", exe.display())),
        "{unit}"
    );
    assert_eq!(release::unit_executable(&unit), Some(exe));
    // The `ExecStartPre` line is *not* what the reader takes: it is the doctor, not the server.
    assert!(
        unit.contains("ExecStartPre=") && !unit.contains("ExecStartPre=ExecStart"),
        "{unit}"
    );
}

#[test]
fn a_binary_run_from_a_release_directory_reports_that_release() {
    // Acceptance bullet 3, measured over a real file in a real tree: the fact is *the path the file is in*, and a
    // binary started through `current` reports the directory the link resolves to — which is what makes the live
    // version unambiguous.
    let dir = TempDir::new("release-version");
    let release = tree(&dir);
    // The test binary is the release's bytes: a copy of *a* program, which is what a hand-seeded tree holds.
    std::fs::copy(env!("CARGO_BIN_EXE_holosmith"), release.binary("v1"))
        .expect("the test binary is copyable");

    let reported = |exe: &Path| -> String {
        let output = std::process::Command::new(exe)
            .args(["version"])
            .output()
            .expect("the copy runs");
        assert!(output.status.success(), "version exited non-zero");
        String::from_utf8(output.stdout).expect("version prints UTF-8")
    };
    assert!(
        reported(&release.binary("v1")).contains("\nrelease v1\n"),
        "the release directory is the fact: {}",
        reported(&release.binary("v1"))
    );
    // Through the link, `current_exe` resolves the symlink (Linux reads `/proc/self/exe`), so the answer is the
    // release directory and not the word `current`.
    let through = release.live().expect("the tree is live");
    assert!(
        reported(&through).contains("\nrelease v1\n"),
        "a binary started through `current` reports nothing: {}",
        reported(&through)
    );
    // And a copy outside the tree reports no release at all, on the same line.
    let loose = dir.file("holosmith");
    std::fs::copy(env!("CARGO_BIN_EXE_holosmith"), &loose).expect("the test binary is copyable");
    assert!(
        reported(&loose).contains("\nrelease -\n"),
        "a binary outside a release directory reports one: {}",
        reported(&loose)
    );
}
