//! The **project file**: a project's own `holosmith.toml`, the second TOML file this build reads.
//!
//! It is read here, beside the machine's [`crate::config`], because it is the same kind of question and it answers the
//! same kind of sentence: [`Problems`]' positions, one `path:line:col: key: message` per problem, so a bad key is one
//! edit at one place. Only `config/` parses TOML in this build, and that is a rule with a test behind it
//! (`only_the_config_module_names_toml_edit`).
//!
//! What the file is for, who writes it and what a project without one runs are [`crate::project`]'s subject: this
//! module is the reader, and that one is the file's name, its bytes and the two writers that commit it (ADR-0189).

use std::collections::{BTreeMap, HashSet};
use std::io::ErrorKind;
use std::path::Path;

use toml_edit::{Document, Item, Key, Value};

use super::{Position, Problem, Problems};
use crate::companion::Companion;
use crate::device::{DeviceBinding, DeviceName, duplicate_device_problem};
use crate::project::{DEFAULT_RECIPE, FILE, SessionSpec, recipe_path_problem};
use crate::runtime::RuntimeName;

/// What a project's own file says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFile {
    /// The recipe's path from the project root: [`DEFAULT_RECIPE`] unless the file names another.
    pub dockerfile: String,
    /// The session declarations, if the file carries a `[session]` table.
    pub session: SessionSpec,
    /// The companion declarations, in file order.
    pub companions: Vec<Companion>,
    /// The project's `[devices]` bindings: logical device names mapped to approved host paths and group ids.
    pub devices: BTreeMap<DeviceName, DeviceBinding>,
}

impl Default for ProjectFile {
    /// The file a project that carries none is read as: the default recipe.
    fn default() -> Self {
        Self {
            dockerfile: DEFAULT_RECIPE.to_string(),
            session: SessionSpec::default(),
            companions: Vec::new(),
            devices: BTreeMap::new(),
        }
    }
}

/// What `project_root`'s own file says, or the default when it carries none.
///
/// An absent file is the ordinary case and not a refusal: every project made by this build's two writers has one, and
/// one cloned by a release before this file existed does not. A file that exists and cannot be read, cannot be parsed,
/// names a key this build does not have, or names a path outside the tree is a [`Problems`] — every problem in it at
/// once, each at the key that caused it.
pub fn read(project_root: &Path) -> Result<ProjectFile, Problems> {
    let path = project_root.join(FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(ProjectFile::default()),
        Err(error) => {
            return Err(Problems::new(
                &path,
                vec![Problem::new(
                    None,
                    None,
                    format!(
                        "could not be read ({error}): which image this project's sessions run is in this file"
                    ),
                )],
            ));
        }
    };
    parse(&path, &text)
}

fn parse(path: &Path, text: &str) -> Result<ProjectFile, Problems> {
    let document = match Document::parse(text) {
        Ok(document) => document,
        Err(error) => {
            let position = error
                .span()
                .map(|span| Position::at_offset(text, span.start));
            return Err(Problems::new(
                path,
                vec![Problem::new(position, None, error.message().to_string())],
            ));
        }
    };
    let mut problems: Vec<Problem> = Vec::new();
    let mut file = ProjectFile::default();
    let mut named_at: Option<Position> = None;
    let table = document.as_table();
    for (key, item) in table.iter() {
        let position = key_position(text, table, key);
        match key {
            // Generated on create and never read: the directory is the name, and a value nothing reads is a value
            // there is nothing to check.
            "name" => {}
            "dockerfile" => {
                named_at = position;
                let value = item.as_value();
                match value.and_then(Value::as_str) {
                    Some(named) => file.dockerfile = named.to_string(),
                    None => problems.push(Problem::new(
                        position,
                        Some(key.to_string()),
                        format!(
                            "expected a string, found {}",
                            value.map_or("nothing", Value::type_name)
                        ),
                    )),
                }
            }
            "session" => parse_session(text, item, position, &mut file.session, &mut problems),
            "companion" => {
                parse_companions(text, item, position, &mut file.companions, &mut problems)
            }
            "devices" => {
                file.devices = super::schema::parse_devices_table(
                    text,
                    &document,
                    item,
                    position,
                    &mut problems,
                );
            }
            unknown => problems.push(Problem::new(
                position,
                Some(unknown.to_string()),
                "unknown key",
            )),
        }
    }
    if let Some(problem) = recipe_path_problem(&file.dockerfile) {
        problems.push(Problem::new(
            named_at,
            Some("dockerfile".to_string()),
            problem,
        ));
    }
    if problems.is_empty() {
        Ok(file)
    } else {
        Err(Problems::new(path, problems))
    }
}

fn key_position(text: &str, table: &toml_edit::Table, key: &str) -> Option<Position> {
    table
        .key(key)
        .and_then(Key::span)
        .map(|span| Position::at_offset(text, span.start))
}

fn parse_session(
    text: &str,
    item: &Item,
    item_position: Option<Position>,
    session: &mut SessionSpec,
    problems: &mut Vec<Problem>,
) {
    if let Some(section) = item.as_table() {
        for (field, entry) in section.iter() {
            let position = key_position(text, section, field);
            parse_session_field(
                text,
                field,
                position,
                entry.as_value(),
                entry.type_name(),
                session,
                problems,
            );
        }
    } else if let Some(inline) = item.as_value().and_then(Value::as_inline_table) {
        for (field, value) in inline.iter() {
            let position = inline
                .get_key_value(field)
                .and_then(|(key, _)| key.span())
                .map(|span| Position::at_offset(text, span.start));
            parse_session_field(
                text,
                field,
                position,
                Some(value),
                value.type_name(),
                session,
                problems,
            );
        }
    } else {
        problems.push(Problem::new(
            item_position,
            Some("session".to_string()),
            format!("expected a table of settings, found {}", item.type_name()),
        ));
    }
}

fn parse_session_field(
    _text: &str,
    field: &str,
    position: Option<Position>,
    value: Option<&Value>,
    found_type: &str,
    session: &mut SessionSpec,
    problems: &mut Vec<Problem>,
) {
    match field {
        "runtime" => match value.and_then(Value::as_str) {
            Some(named) => match RuntimeName::parse(named) {
                Ok(runtime) => session.runtime = Some(runtime),
                Err(message) => problems.push(Problem::new(
                    position,
                    Some("session.runtime".to_string()),
                    message,
                )),
            },
            None => problems.push(Problem::new(
                position,
                Some("session.runtime".to_string()),
                format!("expected a string, found {found_type}"),
            )),
        },
        "devices" => {
            let devices = parse_devices(value, found_type, position, "session.devices", problems);
            if let Some(problem) = duplicate_device_problem(&devices) {
                problems.push(Problem::new(
                    position,
                    Some("session.devices".to_string()),
                    problem,
                ));
            }
            session.devices = devices;
        }
        unknown => problems.push(Problem::new(
            position,
            Some(format!("session.{unknown}")),
            "unknown key",
        )),
    }
}

fn parse_devices(
    value: Option<&Value>,
    found_type: &str,
    position: Option<Position>,
    key: &str,
    problems: &mut Vec<Problem>,
) -> Vec<DeviceName> {
    let Some(array) = value.and_then(Value::as_array) else {
        problems.push(Problem::new(
            position,
            Some(key.to_string()),
            format!("expected an array of strings, found {found_type}"),
        ));
        return Vec::new();
    };
    let mut devices = Vec::new();
    for element in array.iter() {
        let Some(text) = element.as_str() else {
            problems.push(Problem::new(
                position,
                Some(key.to_string()),
                format!(
                    "expected a string in the device list, found {}",
                    element.type_name()
                ),
            ));
            continue;
        };
        match DeviceName::parse(text) {
            Ok(device) => devices.push(device),
            Err(message) => problems.push(Problem::new(position, Some(key.to_string()), message)),
        }
    }
    devices
}

fn parse_companions(
    text: &str,
    item: &Item,
    item_position: Option<Position>,
    companions: &mut Vec<Companion>,
    problems: &mut Vec<Problem>,
) {
    let Some(tables) = item.as_array_of_tables() else {
        problems.push(Problem::new(
            item_position,
            Some("companion".to_string()),
            format!("expected an array of tables, found {}", item.type_name()),
        ));
        return;
    };
    let mut seen_names = HashSet::new();
    for (index, table) in tables.iter().enumerate() {
        let prefix = format!("companion.{index}");
        let mut name: Option<String> = None;
        let mut name_at = None;
        let mut name_type_error = false;
        let mut dockerfile: Option<String> = None;
        let mut dockerfile_at = None;
        let mut dockerfile_type_error = false;
        let mut runtime: Option<RuntimeName> = None;
        let mut devices: Vec<DeviceName> = Vec::new();
        let mut devices_at = None;
        for (field, entry) in table.iter() {
            let position = key_position(text, table, field);
            match field {
                "name" => {
                    name_at = position;
                    match entry.as_value().and_then(Value::as_str) {
                        Some(value) => name = Some(value.to_string()),
                        None => {
                            name_type_error = true;
                            problems.push(Problem::new(
                                position,
                                Some(format!("{prefix}.name")),
                                format!(
                                    "expected a string, found {}",
                                    entry.as_value().map_or("nothing", Value::type_name)
                                ),
                            ));
                        }
                    }
                }
                "dockerfile" => {
                    dockerfile_at = position;
                    match entry.as_value().and_then(Value::as_str) {
                        Some(value) => dockerfile = Some(value.to_string()),
                        None => {
                            dockerfile_type_error = true;
                            problems.push(Problem::new(
                                position,
                                Some(format!("{prefix}.dockerfile")),
                                format!(
                                    "expected a string, found {}",
                                    entry.as_value().map_or("nothing", Value::type_name)
                                ),
                            ));
                        }
                    }
                }
                "runtime" => match entry.as_value().and_then(Value::as_str) {
                    Some(value) => match RuntimeName::parse(value) {
                        Ok(parsed) => runtime = Some(parsed),
                        Err(message) => problems.push(Problem::new(
                            position,
                            Some(format!("{prefix}.runtime")),
                            message,
                        )),
                    },
                    None => problems.push(Problem::new(
                        position,
                        Some(format!("{prefix}.runtime")),
                        format!(
                            "expected a string, found {}",
                            entry.as_value().map_or("nothing", Value::type_name)
                        ),
                    )),
                },
                "devices" => {
                    devices_at = position;
                    devices = parse_devices(
                        entry.as_value(),
                        entry.as_value().map_or("nothing", Value::type_name),
                        position,
                        &format!("{prefix}.devices"),
                        problems,
                    );
                }
                unknown => problems.push(Problem::new(
                    position,
                    Some(format!("{prefix}.{unknown}")),
                    "unknown key",
                )),
            }
        }
        let companion = Companion {
            name: name.unwrap_or_default(),
            dockerfile: dockerfile.unwrap_or_default(),
            runtime,
            devices,
        };
        let mut name_valid = true;
        for (field, problem) in companion.field_problems() {
            if field == "name" {
                name_valid = false;
            }
            let (at, key) = match field {
                "name" if name_type_error => continue,
                "name" => (name_at, format!("{prefix}.name")),
                "dockerfile" if dockerfile_type_error => continue,
                "dockerfile" => (dockerfile_at, format!("{prefix}.dockerfile")),
                "devices" => (devices_at, format!("{prefix}.devices")),
                _ => (None, format!("{prefix}.{field}")),
            };
            problems.push(Problem::new(at, Some(key), problem));
        }
        if name_valid {
            let value = &companion.name;
            if !seen_names.insert(value.clone()) {
                problems.push(Problem::new(
                    name_at,
                    Some(format!("{prefix}.name")),
                    format!("{value:?} is listed twice"),
                ));
            }
        }
        companions.push(companion);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    use crate::project::render;

    /// A scratch directory named for the test, made fresh and removed by the test that made it.
    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "holosmith-config-project-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the scratch directory is creatable");
        path
    }

    #[test]
    fn a_project_with_no_file_is_read_as_the_default_recipe() {
        let root = scratch("absent");
        let file = read(&root).expect("an absent file is the default");
        assert_eq!(
            file,
            ProjectFile {
                dockerfile: crate::project::DEFAULT_RECIPE.to_string(),
                ..ProjectFile::default()
            }
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_generated_file_parses_back_to_the_value_it_was_written_from() {
        for (name, dockerfile) in [
            ("myrepo", "docker/Dockerfile"),
            ("v0.2.1", "docker/other.Dockerfile"),
        ] {
            let root = scratch(&format!("generated-{name}"));
            std::fs::write(root.join(FILE), render(name, dockerfile))
                .expect("the file is writable");
            let file = read(&root).expect("a generated file is valid");
            assert_eq!(
                file,
                ProjectFile {
                    dockerfile: dockerfile.to_string(),
                    ..ProjectFile::default()
                }
            );
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn a_named_recipe_replaces_the_default_and_the_name_is_never_read() {
        let root = scratch("named");
        std::fs::write(
            root.join(FILE),
            "name = \"something-else\"\ndockerfile = \"recipes/agent.Dockerfile\"\n",
        )
        .expect("the file is writable");
        assert_eq!(
            read(&root).expect("a named recipe is valid").dockerfile,
            "recipes/agent.Dockerfile"
        );
        // The name may be anything at all: nothing reads it, so there is nothing to be wrong with it.
        std::fs::write(root.join(FILE), "name = 5\n").expect("the file is writable");
        assert_eq!(
            read(&root).expect("an unread name is not a problem"),
            ProjectFile::default()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_named_path_outside_the_project_is_refused_at_its_own_line() {
        let root = scratch("escape");
        for dockerfile in [
            "../elsewhere.Dockerfile",
            "docker/../../elsewhere.Dockerfile",
            "/etc/Dockerfile",
            "",
        ] {
            std::fs::write(
                root.join(FILE),
                format!("name = \"escape\"\ndockerfile = \"{dockerfile}\"\n"),
            )
            .expect("the file is writable");
            let problems = read(&root).expect_err(dockerfile);
            let sentence = problems.to_string();
            assert!(
                sentence.starts_with(&format!("{}:2:1: dockerfile: ", root.join(FILE).display())),
                "the problem is not at the line that named the path: {sentence}"
            );
            assert!(
                sentence.contains("inside the project"),
                "the sentence does not say the boundary: {sentence}"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_unknown_key_is_refused_with_its_position() {
        let root = scratch("unknown");
        std::fs::write(root.join(FILE), "name = \"a\"\nrecipe = \"x\"\n")
            .expect("the file is writable");
        let problems = read(&root).expect_err("an unknown key is refused");
        assert_eq!(
            problems.to_string(),
            format!(
                "{}:2:1: recipe: unknown key\n1 problem in {}\n",
                root.join(FILE).display(),
                root.join(FILE).display()
            )
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_syntax_error_and_a_wrong_type_are_one_problem_each() {
        let root = scratch("shapes");
        std::fs::write(root.join(FILE), "dockerfile = \n").expect("the file is writable");
        let sentence = read(&root)
            .expect_err("a truncated file is refused")
            .to_string();
        assert!(
            sentence.starts_with(&format!("{}:", root.join(FILE).display())),
            "a syntax error names the file: {sentence}"
        );
        std::fs::write(root.join(FILE), "dockerfile = 1\n").expect("the file is writable");
        let sentence = read(&root).expect_err("a number is not a path").to_string();
        assert!(
            sentence.contains("expected a string, found integer"),
            "the wrong type's sentence says which type it found: {sentence}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod declaration_tests {
    use super::*;
    use crate::device::DeviceName;
    use crate::project::DEFAULT_RECIPE;
    use crate::runtime::RuntimeName;
    use std::path::PathBuf;

    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "holosmith-config-project-decl-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the scratch directory is creatable");
        path
    }

    #[test]
    fn session_runtime_devices_and_companions_parse_into_typed_declarations() {
        let root = scratch("full");
        std::fs::write(
            root.join(FILE),
            r#"name = "holosmith"
dockerfile = "docker/Dockerfile"

[session]
runtime = "sysbox"
devices = ["esp32", "camera"]

[[companion]]
name = "firecracker"
dockerfile = "docker/firecracker.Dockerfile"
runtime = "sysbox"
devices = ["esp32"]
"#,
        )
        .expect("the file is writable");
        let file = read(&root).expect("the declarations are valid");
        assert_eq!(file.dockerfile, "docker/Dockerfile");
        assert_eq!(
            file.session.runtime,
            Some(RuntimeName::parse("sysbox").expect("valid"))
        );
        assert_eq!(
            file.session.devices,
            vec![
                DeviceName::parse("esp32").expect("valid"),
                DeviceName::parse("camera").expect("valid")
            ]
        );
        assert_eq!(file.companions.len(), 1);
        let companion = &file.companions[0];
        assert_eq!(companion.name, "firecracker");
        assert_eq!(companion.dockerfile, "docker/firecracker.Dockerfile");
        assert_eq!(
            companion.runtime,
            Some(RuntimeName::parse("sysbox").expect("valid"))
        );
        assert_eq!(
            companion.devices,
            vec![DeviceName::parse("esp32").expect("valid")]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn absent_declarations_are_the_default_recipe_and_no_session_or_companions() {
        let root = scratch("empty");
        let file = read(&root).expect("an absent file is the default");
        assert_eq!(file.dockerfile, DEFAULT_RECIPE);
        assert_eq!(file.session, crate::project::SessionSpec::default());
        assert!(file.companions.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn unknown_keys_in_session_and_companions_are_refused_at_their_key() {
        let root = scratch("unknown");
        std::fs::write(
            root.join(FILE),
            "session = { runtime = \"runc\", extra = true }\n\n[[companion]]\nname = \"a\"\ndockerfile = \"a.Dockerfile\"\nargs = [\"--privileged\"]\n",
        )
        .expect("the file is writable");
        let sentence = read(&root)
            .expect_err("unknown keys are refused")
            .to_string();
        assert!(
            sentence.contains("session.extra: unknown key"),
            "{sentence}"
        );
        assert!(
            sentence.contains("companion.0.args: unknown key"),
            "{sentence}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_companion_requires_a_name_and_a_recipe_and_a_unique_name() {
        let root = scratch("companion-required");
        std::fs::write(root.join(FILE), "[[companion]]\nname = \"a\"\n")
            .expect("the file is writable");
        let sentence = read(&root).expect_err("dockerfile is required").to_string();
        assert!(
            sentence.contains("companion.0.dockerfile: must name a file inside the project"),
            "{sentence}"
        );

        std::fs::write(
            root.join(FILE),
            "[[companion]]\ndockerfile = \"a.Dockerfile\"\n",
        )
        .expect("the file is writable");
        let sentence = read(&root).expect_err("name is required").to_string();
        assert!(sentence.contains("companion.0.name:"), "{sentence}");

        std::fs::write(
            root.join(FILE),
            "[[companion]]\nname = \"a\"\ndockerfile = \"a.Dockerfile\"\n\n[[companion]]\nname = \"a\"\ndockerfile = \"b.Dockerfile\"\n",
        )
        .expect("the file is writable");
        let sentence = read(&root)
            .expect_err("duplicate names are refused")
            .to_string();
        assert!(sentence.contains("companion.1.name:"), "{sentence}");
        assert!(sentence.contains("listed twice"), "{sentence}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_companion_recipe_outside_the_project_is_refused_at_its_key() {
        let root = scratch("companion-escape");
        std::fs::write(
            root.join(FILE),
            "[[companion]]\nname = \"a\"\ndockerfile = \"../outside.Dockerfile\"\n",
        )
        .expect("the file is writable");
        let sentence = read(&root)
            .expect_err("a path outside the project is refused")
            .to_string();
        assert!(
            sentence.contains("companion.0.dockerfile: must be a path inside the project"),
            "{sentence}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_logical_runtime_or_device_that_is_not_one_is_refused_at_its_key() {
        let root = scratch("logical");
        std::fs::write(root.join(FILE), "session = { runtime = \"Sysbox\" }\n")
            .expect("the file is writable");
        let sentence = read(&root)
            .expect_err("an uppercase runtime is refused")
            .to_string();
        assert!(sentence.contains("session.runtime:"), "{sentence}");

        std::fs::write(root.join(FILE), "session = { devices = [\"ESP32\"] }\n")
            .expect("the file is writable");
        let sentence = read(&root)
            .expect_err("an uppercase device is refused")
            .to_string();
        assert!(sentence.contains("session.devices:"), "{sentence}");

        std::fs::write(
            root.join(FILE),
            "session = { devices = [\"esp32\", \"esp32\"] }\n",
        )
        .expect("the file is writable");
        let sentence = read(&root)
            .expect_err("a duplicate device is refused")
            .to_string();
        assert!(sentence.contains("session.devices:"), "{sentence}");
        assert!(sentence.contains("listed twice"), "{sentence}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn project_devices_parse_into_typed_bindings_and_refuse_bad_values_at_their_key() {
        let root = scratch("devices");
        std::fs::write(
            root.join(FILE),
            r#"[devices]
esp32 = { path = "/dev/ttyUSB0", gid = 993, projects = ["demo", "other"] }
camera = { path = "/dev/video0" }

[devices.nested]
path = "/dev/ttyACM0"
gid = 20
"#,
        )
        .expect("the file is writable");
        let file = read(&root).expect("the device table is valid");
        let esp32 = file
            .devices
            .get(&DeviceName::parse("esp32").expect("valid"))
            .expect("esp32 parsed");
        assert_eq!(esp32.path, Path::new("/dev/ttyUSB0"));
        assert_eq!(esp32.gid, Some(993));
        assert_eq!(
            esp32.projects,
            Some(vec!["demo".to_string(), "other".to_string()])
        );
        let camera = file
            .devices
            .get(&DeviceName::parse("camera").expect("valid"))
            .expect("camera parsed");
        assert_eq!(camera.gid, None);
        assert_eq!(camera.projects, None);
        let nested = file
            .devices
            .get(&DeviceName::parse("nested").expect("valid"))
            .expect("nested parsed");
        assert_eq!(nested.path, Path::new("/dev/ttyACM0"));
        assert_eq!(nested.gid, Some(20));

        for (text, wanted) in [
            (
                "[devices]\nESP32 = { path = \"/dev/ttyUSB0\" }\n",
                "devices.ESP32: device",
            ),
            (
                "[devices]\nesp32 = \"ttyUSB0\"\n",
                "devices.esp32: expected a table",
            ),
            (
                "[devices]\nesp32 = { path = \"/dev/ttyUSB0\", mode = \"rw\" }\n",
                "devices.esp32.mode: unknown key",
            ),
            (
                "[devices]\nesp32 = { path = 3 }\n",
                "devices.esp32.path: expected string, found integer",
            ),
            (
                "[devices]\nesp32 = { path = \"dev/ttyUSB0\" }\n",
                "devices.esp32.path: must be an absolute path",
            ),
            (
                "[devices]\nesp32 = { gid = 993 }\n",
                "devices.esp32.path: is required",
            ),
            (
                "[devices]\nesp32 = { path = \"/dev/ttyUSB0\", gid = -1 }\n",
                "devices.esp32.gid: must be between 0",
            ),
            (
                "[devices]\nesp32 = { path = \"/dev/ttyUSB0\", projects = \"demo\" }\n",
                "devices.esp32.projects: expected array of strings",
            ),
            (
                "[devices]\nesp32 = { path = \"/dev/ttyUSB0\", projects = [\"../bad\"] }\n",
                "devices.esp32.projects:",
            ),
            (
                "[devices]\nesp32 = { path = \"/dev/ttyUSB0\", projects = [\"demo\", \"demo\"] }\n",
                "devices.esp32.projects:",
            ),
        ] {
            std::fs::write(root.join(FILE), text).expect("the file is writable");
            let sentence = read(&root).expect_err(text).to_string();
            assert!(
                sentence.contains(wanted),
                "{text:?} answered {sentence:?}, wanted {wanted:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_old_single_key_project_file_still_reads_and_wrong_shapes_are_named() {
        let root = scratch("shapes");
        std::fs::write(root.join(FILE), "session = \"sysbox\"\n").expect("the file is writable");
        let sentence = read(&root)
            .expect_err("a string is not a session table")
            .to_string();
        assert!(sentence.contains("session: expected a table"), "{sentence}");

        std::fs::write(root.join(FILE), "companion = 5\n").expect("the file is writable");
        let sentence = read(&root)
            .expect_err("a number is not a companion list")
            .to_string();
        assert!(sentence.contains("companion: expected"), "{sentence}");

        std::fs::write(root.join(FILE), "session = { devices = \"esp32\" }\n")
            .expect("the file is writable");
        let sentence = read(&root)
            .expect_err("a string is not a device list")
            .to_string();
        assert!(sentence.contains("session.devices: expected"), "{sentence}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
