//! The install tree as its readers see it: where `--root`, `--config` and the account's own defaults put every path.
//!
//! The tree's writer is `scripts/deploy.sh`, so what is measured here is the resolution `doctor`, `uninstall`, the
//! release tree the update route names and `version` all read through: one root, one config file beside it, and the
//! paths derived from the pair. A second spelling of `<root>/releases` is what makes a command report a machine it is
//! not looking at, which is why the derivation is one value and the assertions below are about its parts.

use std::path::Path;

use holosmith::config;
use holosmith::paths::{self, Root};

mod support;
use support::TempDir;

#[test]
fn the_root_and_the_config_are_what_the_flags_name_and_absolute() {
    let dir = TempDir::new("paths-resolve");
    // A relative input is made absolute, so a path one command prints means the same tree from another directory.
    let root = Root::resolve(Some("target/tree".into()), Some(dir.file("holosmith.toml")));
    assert_eq!(
        root.path(),
        std::path::absolute("target/tree").expect("a relative path")
    );

    let root = Root::resolve(Some(dir.file("tree")), Some(dir.file("holosmith.toml")));
    assert_eq!(root.path(), dir.file("tree"));
    assert_eq!(root.config_file(), dir.file("holosmith.toml"));
    assert_eq!(root.describe(), dir.file("tree").display().to_string());
}

#[test]
fn every_state_path_hangs_off_the_root_and_the_config_does_not() {
    let dir = TempDir::new("paths-derive");
    let root = Root::resolve(
        Some(dir.file("tree")),
        Some(dir.file("config/holosmith.toml")),
    );
    // The four paths a reader asks for, each one `<root>/…`: nothing is prefixed and nothing is conditional.
    assert_eq!(root.data_root(), dir.file("tree").join(config::DATA_DIR));
    assert_eq!(
        root.projects_root(),
        dir.file("tree").join(config::PROJECTS_DIR)
    );
    assert_eq!(
        root.releases(),
        dir.file("tree").join(holosmith::release::RELEASES)
    );
    assert_eq!(
        root.current(),
        dir.file("tree").join(holosmith::release::CURRENT)
    );
    // The config file is **not** under the root: it is the one file a person edits, and `--root` moves the state only.
    assert_eq!(root.config_file(), dir.file("config/holosmith.toml"));
    assert!(
        !root.config_file().starts_with(root.path()),
        "the config file is inside the root, so `--root` moved a file it must not"
    );
}

#[test]
fn the_unit_is_beside_the_config_in_the_users_own_manager_directory() {
    let dir = TempDir::new("paths-unit");
    // `--config ~/.config/holosmith.toml` is the shape ADR-0088 decided: the same file, the account's own home.
    let root = Root::resolve(
        Some(dir.file("tree")),
        Some(dir.file(".config/holosmith.toml")),
    );
    assert_eq!(
        root.unit(),
        dir.file(".config/systemd/user/holosmith.service")
    );
    assert_eq!(
        root.unit().file_name().and_then(|name| name.to_str()),
        Some(paths::UNIT_NAME),
        "the unit's name is the argument `systemctl` gets, and one constant spells it"
    );
    assert_eq!(
        root.config_dir(),
        Some(dir.file(".config")),
        "the unit's directory is derived from the config's, so `--config` is what moves the unit"
    );
    // A second tree is a second unit: nothing here reads the account's own.
    let other = Root::resolve(
        Some(dir.file("elsewhere")),
        Some(dir.file("b/holosmith.toml")),
    );
    assert_ne!(root.unit(), other.unit());
}

#[test]
fn a_relative_config_is_made_absolute_before_its_unit_is_derived() {
    // A bare file name has no directory of its own, so the only way this value means one tree is to resolve it against
    // the caller's directory — which is what a command's path arguments do, and what makes the unit's path absolute
    // too. Under `/` there is no parent at all, and the path stays what it says rather than becoming a relative one.
    let root = Root::resolve(Some("tree".into()), Some("holosmith.toml".into()));
    assert!(root.config_file().is_absolute());
    assert_eq!(
        root.unit(),
        root.config_dir()
            .expect("an absolute config has a directory")
            .join("systemd/user")
            .join(paths::UNIT_NAME)
    );
    let under_root = Root::resolve(Some("tree".into()), Some("/".into()));
    assert_eq!(
        under_root.unit(),
        Path::new("/systemd/user").join(paths::UNIT_NAME)
    );
}

#[test]
fn the_config_an_install_writes_names_the_root_it_was_installed_under() {
    let dir = TempDir::new("paths-config");
    let root = Root::resolve(Some(dir.file("tree")), Some(dir.file("holosmith.toml")));
    let machine = config::Config::default();
    let installed = root.config(&machine);
    assert_eq!(installed.data_root, root.data_root());
    assert_eq!(installed.projects_root, root.projects_root());
    // Everything else is a fact about the host and stays as it is: rewriting a listen address would describe a
    // machine that does not exist.
    assert_eq!(installed.control_listen, machine.control_listen);
    assert_eq!(installed.base_image, machine.base_image);
}
