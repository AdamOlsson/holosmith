//! The one table of config keys.
//!
//! Every key the file may hold is one row: where it lives, how it is written, and how it is
//! read into [`Config`]. Adding a key later is one field, one row here, one semantic rule
//! if the value can be impossible, and one test (ADR-0006).

use std::collections::{BTreeMap, HashSet};
use std::net::SocketAddr;
use std::path::PathBuf;

use toml_edit::{Document, Item, Key, Value};

use super::problem::{Position, Problem};
use super::{Config, LinearMcp, Origin};
use crate::device::{DeviceBinding, DeviceName};
use crate::dictation::{DictationGpu, language_problem};
use crate::runtime::{Backend, RuntimeName, host_runtime_problem};

/// How a key's value is written in TOML.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    String,
    Integer,
    Boolean,
    StringArray,
}

impl Kind {
    /// True when `value` has the shape this kind is written in.
    fn accepts(self, value: &Value) -> bool {
        match self {
            Self::String => value.is_str(),
            Self::Integer => value.is_integer(),
            Self::Boolean => value.is_bool(),
            Self::StringArray => value
                .as_array()
                .is_some_and(|array| array.iter().all(Value::is_str)),
        }
    }

    /// How the kind is named in an "expected …, found …" message.
    fn describe(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Integer => "integer",
            Self::Boolean => "boolean",
            Self::StringArray => "array of strings",
        }
    }
}

/// One key the config file may hold.
pub struct KeySpec {
    /// The dotted path: `machine_name`, or `merge.targets`.
    pub path: &'static str,
    /// The section the key lives in, or `None` for a flat key.
    pub section: Option<&'static str>,
    pub kind: Kind,
    /// Read the key's value into `Config`; the message says why the value was refused.
    pub set: fn(&mut Config, &Value) -> Result<(), String>,
}

/// Every key, in the order `config show` writes them: flat keys first, then the sections.
/// TOML requires that order too, and the render round-trip test enforces it.
pub const KNOWN_KEYS: &[KeySpec] = &[
    KeySpec {
        path: "backend",
        section: None,
        kind: Kind::String,
        set: set_backend,
    },
    KeySpec {
        path: "control_listen",
        section: None,
        kind: Kind::String,
        set: set_control_listen,
    },
    KeySpec {
        path: "control_origin",
        section: None,
        kind: Kind::String,
        set: set_control_origin,
    },
    KeySpec {
        path: "allowed_hosts",
        section: None,
        kind: Kind::StringArray,
        set: set_allowed_hosts,
    },
    KeySpec {
        path: "owner",
        section: None,
        kind: Kind::String,
        set: set_owner,
    },
    KeySpec {
        path: "machine_name",
        section: None,
        kind: Kind::String,
        set: set_machine_name,
    },
    KeySpec {
        path: "data_root",
        section: None,
        kind: Kind::String,
        set: set_data_root,
    },
    KeySpec {
        path: "projects_root",
        section: None,
        kind: Kind::String,
        set: set_projects_root,
    },
    KeySpec {
        path: "base_image",
        section: None,
        kind: Kind::String,
        set: set_base_image,
    },
    KeySpec {
        path: "container_cpus",
        section: None,
        kind: Kind::Integer,
        set: set_container_cpus,
    },
    KeySpec {
        path: "container_memory_mb",
        section: None,
        kind: Kind::Integer,
        set: set_container_memory_mb,
    },
    KeySpec {
        path: "container_pids",
        section: None,
        kind: Kind::Integer,
        set: set_container_pids,
    },
    KeySpec {
        path: "docker_host",
        section: None,
        kind: Kind::String,
        set: set_docker_host,
    },
    KeySpec {
        path: "network_default",
        section: None,
        kind: Kind::Boolean,
        set: set_network_default,
    },
    KeySpec {
        path: "max_live_sessions",
        section: None,
        kind: Kind::Integer,
        set: set_max_live_sessions,
    },
    KeySpec {
        path: "project_backup",
        section: None,
        kind: Kind::Boolean,
        set: set_project_backup,
    },
    KeySpec {
        path: "idle_stop_min",
        section: None,
        kind: Kind::Integer,
        set: set_idle_stop_min,
    },
    KeySpec {
        path: "min_free_gb",
        section: None,
        kind: Kind::Integer,
        set: set_min_free_gb,
    },
    KeySpec {
        path: "session_disk_soft_gb",
        section: None,
        kind: Kind::Integer,
        set: set_session_disk_soft_gb,
    },
    KeySpec {
        path: "machine_build_cache_gb",
        section: None,
        kind: Kind::Integer,
        set: set_machine_build_cache_gb,
    },
    KeySpec {
        path: "stopped_ttl_days",
        section: None,
        kind: Kind::Integer,
        set: set_stopped_ttl_days,
    },
    KeySpec {
        path: "merge.targets",
        section: Some("merge"),
        kind: Kind::StringArray,
        set: set_merge_targets,
    },
    KeySpec {
        path: "publish.remotes",
        section: Some("publish"),
        kind: Kind::StringArray,
        set: set_publish_remotes,
    },
    KeySpec {
        path: "egress.allow",
        section: Some("egress"),
        kind: Kind::StringArray,
        set: set_egress_allow,
    },
    KeySpec {
        path: "agent.subagent_timeout_ms",
        section: Some("agent"),
        kind: Kind::Integer,
        set: set_subagent_timeout_ms,
    },
    KeySpec {
        path: "agent.subagent_checkpoint_ms",
        section: Some("agent"),
        kind: Kind::Integer,
        set: set_subagent_checkpoint_ms,
    },
    KeySpec {
        path: "agent.skill_dirs",
        section: Some("agent"),
        kind: Kind::StringArray,
        set: set_skill_dirs,
    },
    KeySpec {
        path: "agent.prompt_dirs",
        section: Some("agent"),
        kind: Kind::StringArray,
        set: set_prompt_dirs,
    },
    KeySpec {
        path: "linear.mcp",
        section: Some("linear"),
        kind: Kind::String,
        set: set_linear_mcp,
    },
    KeySpec {
        path: "dictation.enabled",
        section: Some("dictation"),
        kind: Kind::Boolean,
        set: set_dictation_enabled,
    },
    KeySpec {
        path: "dictation.language",
        section: Some("dictation"),
        kind: Kind::String,
        set: set_dictation_language,
    },
    KeySpec {
        path: "dictation.gpu",
        section: Some("dictation"),
        kind: Kind::String,
        set: set_dictation_gpu,
    },
];

/// The machine-config map sections, whose keys are logical names rather than fixed fields.
pub const MAP_SECTIONS: [&str; 1] = ["runtimes"];

/// Whether `name` is a map section rather than a fixed-key section.
pub fn is_map_section(name: &str) -> bool {
    MAP_SECTIONS.contains(&name)
}

/// Pass 1: every unknown key and every kind mismatch, each at the key that caused it.
///
/// A section may be written as `[merge]` or as `merge = { … }`: both are the same TOML
/// table, and an operator hand-editing the file will eventually write the second.
pub fn walk(text: &str, document: &Document<&str>, problems: &mut Vec<Problem>) {
    let root = document.as_table();
    for (name, item) in root.iter() {
        let position = position_of(text, root, name);
        if is_map_section(name) {
            walk_map_section(text, name, item, position, problems);
            continue;
        }
        if !is_section(name) {
            check_key(name, position, item, problems);
            continue;
        }
        if let Some(table) = item.as_table() {
            for (field, entry) in table.iter() {
                let path = format!("{name}.{field}");
                check_key(&path, position_of(text, table, field), entry, problems);
            }
        } else if let Some(inline) = item.as_value().and_then(Value::as_inline_table) {
            for (field, _) in inline.iter() {
                let Some((key, entry)) = inline.get_key_value(field) else {
                    continue;
                };
                let position = key.span().map(|span| Position::at_offset(text, span.start));
                let path = format!("{name}.{field}");
                check_key(&path, position, entry, problems);
            }
        } else {
            problems.push(Problem::new(
                position,
                Some(name.to_string()),
                format!("expected a table of settings, found {}", item.type_name()),
            ));
        }
    }
}

fn walk_map_section(
    text: &str,
    section: &str,
    item: &Item,
    item_position: Option<Position>,
    problems: &mut Vec<Problem>,
) {
    if let Some(table) = item.as_table() {
        for (logical, entry) in table.iter() {
            let position = position_of(text, table, logical);
            walk_map_item(text, section, logical, position, entry, problems);
        }
    } else if let Some(inline) = item.as_value().and_then(Value::as_inline_table) {
        for (logical, value) in inline.iter() {
            let position = inline
                .get_key_value(logical)
                .and_then(|(key, _)| key.span())
                .map(|span| Position::at_offset(text, span.start));
            walk_map_value(
                text,
                section,
                logical,
                position,
                value,
                value.type_name(),
                None,
                problems,
            );
        }
    } else {
        problems.push(Problem::new(
            item_position,
            Some(section.to_string()),
            format!("expected a table of settings, found {}", item.type_name()),
        ));
    }
}

fn walk_map_item(
    text: &str,
    section: &str,
    logical: &str,
    position: Option<Position>,
    item: &Item,
    problems: &mut Vec<Problem>,
) {
    if let Some(value) = item.as_value()
        && let Some(inline) = value.as_inline_table()
    {
        walk_map_value(
            text,
            section,
            logical,
            position,
            value,
            value.type_name(),
            Some(inline),
            problems,
        );
    } else if let Some(table) = item.as_table() {
        walk_runtime_or_device_key(section, logical, position, problems);
        if section == "runtimes" {
            problems.push(Problem::new(
                position,
                Some(format!("{section}.{logical}")),
                "expected string, found table",
            ));
        } else {
            for (field, entry) in table.iter() {
                let field_position = position_of(text, table, field);
                let value = entry.as_value();
                let found_type = value.map_or(entry.type_name(), Value::type_name);
                walk_device_field(
                    section,
                    logical,
                    field,
                    field_position,
                    value,
                    found_type,
                    problems,
                );
            }
        }
    } else if let Some(value) = item.as_value() {
        walk_map_value(
            text,
            section,
            logical,
            position,
            value,
            value.type_name(),
            None,
            problems,
        );
    } else {
        walk_runtime_or_device_key(section, logical, position, problems);
        problems.push(Problem::new(
            position,
            Some(format!("{section}.{logical}")),
            format!("expected a value, found {}", item.type_name()),
        ));
    }
}

#[allow(clippy::too_many_arguments)]
fn walk_map_value(
    text: &str,
    section: &str,
    logical: &str,
    position: Option<Position>,
    value: &Value,
    found_type: &str,
    inline_devices: Option<&toml_edit::InlineTable>,
    problems: &mut Vec<Problem>,
) {
    walk_runtime_or_device_key(section, logical, position, problems);
    let path = format!("{section}.{logical}");
    if section == "runtimes" {
        if !value.is_str() {
            problems.push(Problem::new(
                position,
                Some(path),
                format!("expected string, found {found_type}"),
            ));
        }
        return;
    }
    if let Some(inline) = value.as_inline_table().or(inline_devices) {
        for (field, entry) in inline.iter() {
            let field_position = inline
                .get_key_value(field)
                .and_then(|(key, _)| key.span())
                .map(|span| Position::at_offset(text, span.start));
            walk_device_field(
                section,
                logical,
                field,
                field_position,
                Some(entry),
                entry.type_name(),
                problems,
            );
        }
    } else {
        problems.push(Problem::new(
            position,
            Some(path),
            format!("expected a table with path, gid and projects, found {found_type}"),
        ));
    }
}

fn walk_runtime_or_device_key(
    section: &str,
    logical: &str,
    position: Option<Position>,
    problems: &mut Vec<Problem>,
) {
    let path = format!("{section}.{logical}");
    let problem = match section {
        "runtimes" => RuntimeName::parse(logical).err(),
        "devices" => DeviceName::parse(logical).err(),
        _ => None,
    };
    if let Some(message) = problem {
        problems.push(Problem::new(position, Some(path), message));
    }
}

#[allow(clippy::too_many_arguments)]
fn walk_device_field(
    section: &str,
    logical: &str,
    field: &str,
    position: Option<Position>,
    value: Option<&Value>,
    found_type: &str,
    problems: &mut Vec<Problem>,
) {
    let path = format!("{section}.{logical}.{field}");
    let kind = match field {
        "path" => Kind::String,
        "gid" => Kind::Integer,
        "projects" => Kind::StringArray,
        _ => {
            problems.push(Problem::new(position, Some(path), "unknown key"));
            return;
        }
    };
    if !value.is_some_and(|value| kind.accepts(value)) {
        problems.push(Problem::new(
            position,
            Some(path),
            format!("expected {}, found {found_type}", kind.describe()),
        ));
    }
}

/// Pass 2: read every key the walk accepted. A key it rejected keeps its built-in default,
/// so the semantic pass still runs on — and still reports — the rest of a broken file.
///
/// Returns the keys this document set, which is how a two-key rule knows when it is
/// comparing a built-in default instead of a value the operator wrote.
pub fn build(
    text: &str,
    document: &Document<&str>,
    config: &mut Config,
    problems: &mut Vec<Problem>,
) -> HashSet<&'static str> {
    let mut applied = HashSet::new();
    for spec in KNOWN_KEYS {
        let Some(value) = item_at(document, spec.path).and_then(Item::as_value) else {
            continue;
        };
        if !spec.kind.accepts(value) {
            continue;
        }
        if let Err(message) = (spec.set)(config, value) {
            problems.push(Problem::new(
                key_position(document, text, spec.path),
                Some(spec.path.to_string()),
                message,
            ));
            continue;
        }
        applied.insert(spec.path);
    }
    build_maps(document, text, config, problems);
    applied
}

fn build_maps(
    document: &Document<&str>,
    text: &str,
    config: &mut Config,
    problems: &mut Vec<Problem>,
) {
    if let Some(table) = document.as_table().get("runtimes") {
        build_runtimes(table, document, text, config, problems);
    }
}

/// Parse a project file's top-level `[devices]` table with the same strict rules and positions as any other key.
pub(crate) fn parse_devices_table(
    text: &str,
    document: &Document<&str>,
    item: &Item,
    item_position: Option<Position>,
    problems: &mut Vec<Problem>,
) -> BTreeMap<DeviceName, DeviceBinding> {
    walk_map_section(text, "devices", item, item_position, problems);
    let mut devices = BTreeMap::new();
    build_devices_into(item, document, text, &mut devices, problems);
    devices
}

fn build_runtimes(
    item: &Item,
    document: &Document<&str>,
    text: &str,
    config: &mut Config,
    problems: &mut Vec<Problem>,
) {
    let mut entries: Vec<(String, Option<&Value>, Option<Position>)> = Vec::new();
    if let Some(table) = item.as_table() {
        for (logical, entry) in table.iter() {
            entries.push((
                logical.to_string(),
                entry.as_value(),
                position_of(text, table, logical),
            ));
        }
    } else if let Some(inline) = item.as_value().and_then(Value::as_inline_table) {
        for (logical, value) in inline.iter() {
            let position = inline
                .get_key_value(logical)
                .and_then(|(key, _)| key.span())
                .map(|span| Position::at_offset(text, span.start));
            entries.push((logical.to_string(), Some(value), position));
        }
    } else {
        return;
    }
    for (logical, value, position) in entries {
        let Ok(name) = RuntimeName::parse(&logical) else {
            continue;
        };
        let Some(host) = value.and_then(Value::as_str) else {
            continue;
        };
        if let Some(problem) = host_runtime_problem(host) {
            let path = format!("runtimes.{logical}");
            let at =
                position.or_else(|| map_field_position(document, text, "runtimes", &logical, None));
            problems.push(Problem::new(at, Some(path), format!("{host:?} {problem}")));
            continue;
        }
        config.runtimes.insert(name, host.to_string());
    }
}

type DeviceEntry<'a> = (
    String,
    Option<&'a Value>,
    Option<&'a Item>,
    Option<Position>,
);

fn build_devices_into(
    item: &Item,
    document: &Document<&str>,
    text: &str,
    devices: &mut BTreeMap<DeviceName, DeviceBinding>,
    problems: &mut Vec<Problem>,
) {
    let mut entries: Vec<DeviceEntry<'_>> = Vec::new();
    if let Some(table) = item.as_table() {
        for (logical, entry) in table.iter() {
            entries.push((
                logical.to_string(),
                entry.as_value(),
                Some(entry),
                position_of(text, table, logical),
            ));
        }
    } else if let Some(inline) = item.as_value().and_then(Value::as_inline_table) {
        for (logical, value) in inline.iter() {
            let position = inline
                .get_key_value(logical)
                .and_then(|(key, _)| key.span())
                .map(|span| Position::at_offset(text, span.start));
            entries.push((logical.to_string(), Some(value), None, position));
        }
    } else {
        return;
    }
    for (logical, value, item_entry, position) in entries {
        let Ok(name) = DeviceName::parse(&logical) else {
            continue;
        };
        let Some(binding) = parse_device_binding(
            document, text, &logical, value, item_entry, position, problems,
        ) else {
            continue;
        };
        devices.insert(name, binding);
    }
}

#[allow(clippy::too_many_arguments)]
fn parse_device_binding(
    document: &Document<&str>,
    text: &str,
    logical: &str,
    value: Option<&Value>,
    item_entry: Option<&Item>,
    entry_position: Option<Position>,
    problems: &mut Vec<Problem>,
) -> Option<DeviceBinding> {
    let inline = value.and_then(Value::as_inline_table);
    let table = item_entry.and_then(Item::as_table);
    let fields: Vec<(String, Option<&Value>, Option<Position>)> = if let Some(inline) = inline {
        inline
            .iter()
            .map(|(field, entry)| {
                let position = inline
                    .get_key_value(field)
                    .and_then(|(key, _)| key.span())
                    .map(|span| Position::at_offset(text, span.start));
                (field.to_string(), Some(entry), position)
            })
            .collect()
    } else {
        let table = table?;
        table
            .iter()
            .map(|(field, entry)| {
                (
                    field.to_string(),
                    entry.as_value(),
                    position_of(text, table, field),
                )
            })
            .collect()
    };
    let mut path: Option<PathBuf> = None;
    let mut gid: Option<u32> = None;
    let mut projects: Option<Vec<String>> = None;
    let mut invalid = false;
    for (field, value, position) in fields {
        match field.as_str() {
            "path" => match value.and_then(Value::as_str) {
                Some(text_path) => {
                    let candidate = PathBuf::from(text_path);
                    if !candidate.is_absolute() {
                        problems.push(Problem::new(
                            position,
                            Some(format!("devices.{logical}.path")),
                            "must be an absolute path",
                        ));
                        invalid = true;
                    } else {
                        path = Some(candidate);
                    }
                }
                None => invalid = true,
            },
            "gid" => match value.and_then(Value::as_integer) {
                Some(number) => match u32::try_from(number) {
                    Ok(value) => gid = Some(value),
                    Err(_) => {
                        problems.push(Problem::new(
                            position,
                            Some(format!("devices.{logical}.gid")),
                            format!("must be between 0 and {}, not {number}", u32::MAX),
                        ));
                        invalid = true;
                    }
                },
                None => invalid = true,
            },
            "projects" => match value.and_then(Value::as_array).map(|array| {
                array
                    .iter()
                    .map(|element| element.as_str().map(str::to_string))
                    .collect::<Option<Vec<String>>>()
            }) {
                Some(Some(list)) => {
                    let mut seen = HashSet::new();
                    let mut list_ok = true;
                    for project in &list {
                        if !crate::project::name_is_valid(project) {
                            problems.push(Problem::new(
                                position,
                                Some(format!("devices.{logical}.projects")),
                                format!("{project:?} is not a project name"),
                            ));
                            list_ok = false;
                        }
                        if !seen.insert(project.as_str()) {
                            problems.push(Problem::new(
                                position,
                                Some(format!("devices.{logical}.projects")),
                                format!("{project:?} is listed twice"),
                            ));
                            list_ok = false;
                        }
                    }
                    if list_ok {
                        projects = Some(list);
                    } else {
                        invalid = true;
                    }
                }
                _ => invalid = true,
            },
            _ => {}
        }
    }
    let Some(path) = path else {
        if !invalid {
            let at = entry_position
                .or_else(|| map_field_position(document, text, "devices", logical, Some("path")));
            problems.push(Problem::new(
                at,
                Some(format!("devices.{logical}.path")),
                "is required: a device mapping names an absolute host path",
            ));
        }
        return None;
    };
    if invalid {
        return None;
    }
    Some(DeviceBinding {
        path,
        gid,
        projects,
    })
}

fn map_field_position(
    document: &Document<&str>,
    text: &str,
    section: &str,
    logical: &str,
    field: Option<&str>,
) -> Option<Position> {
    let root = document.as_table();
    let item = root.get(section)?;
    if let Some(table) = item.as_table() {
        let key = match field {
            None => table.key(logical),
            Some(field) => table.get(logical).and_then(|entry| {
                entry
                    .as_table()
                    .and_then(|inner| inner.key(field))
                    .or_else(|| {
                        entry
                            .as_value()
                            .and_then(Value::as_inline_table)
                            .and_then(|inline| inline.get_key_value(field))
                            .map(|(key, _)| key)
                    })
            }),
        };
        return key
            .and_then(Key::span)
            .map(|span| Position::at_offset(text, span.start));
    }
    let inline = item.as_value().and_then(Value::as_inline_table)?;
    let key = match field {
        None => inline.get_key_value(logical).map(|(key, _)| key)?,
        Some(field) => inline
            .get_key_value(logical)
            .and_then(|(_, value)| value.as_inline_table())
            .and_then(|inner| inner.get_key_value(field))
            .map(|(key, _)| key)?,
    };
    key.span().map(|span| Position::at_offset(text, span.start))
}

/// The item a dotted key path names, if the document holds one.
pub fn item_at<'document>(
    document: &'document Document<&str>,
    path: &str,
) -> Option<&'document Item> {
    let (head, tail) = split(path);
    let item = document.as_table().get(head)?;
    match tail {
        None => Some(item),
        Some(tail) => section_member(item, tail),
    }
}

/// A key inside a section, whether the section is written `[merge]` or `merge = { … }`.
fn section_member<'document>(item: &'document Item, field: &str) -> Option<&'document Item> {
    if let Some(table) = item.as_table() {
        return table.get(field);
    }
    item.as_value()
        .and_then(Value::as_inline_table)
        .and_then(|inline| inline.get_key_value(field))
        .map(|(_, entry)| entry)
}

/// Where a dotted key path is in the file, if the document holds one.
pub fn key_position(document: &Document<&str>, text: &str, path: &str) -> Option<Position> {
    let (head, tail) = split(path);
    let table = document.as_table();
    let key = match tail {
        None => table.key(head),
        Some(field) => {
            let item = table.get(head)?;
            match item.as_table() {
                Some(section) => section.key(field),
                None => item
                    .as_value()
                    .and_then(Value::as_inline_table)
                    .and_then(|inline| inline.get_key_value(field))
                    .map(|(key, _)| key),
            }
        }
    };
    key.and_then(Key::span)
        .map(|span| Position::at_offset(text, span.start))
}

/// One key: known or unknown, right shape or wrong shape.
fn check_key(path: &str, position: Option<Position>, item: &Item, problems: &mut Vec<Problem>) {
    let Some(spec) = spec(path) else {
        problems.push(Problem::new(
            position,
            Some(path.to_string()),
            "unknown key",
        ));
        return;
    };
    match item.as_value() {
        Some(value) if spec.kind.accepts(value) => {}
        Some(value) => problems.push(Problem::new(
            position,
            Some(path.to_string()),
            format!(
                "expected {}, found {}",
                spec.kind.describe(),
                value.type_name()
            ),
        )),
        None => problems.push(Problem::new(
            position,
            Some(path.to_string()),
            format!(
                "expected {}, found {}",
                spec.kind.describe(),
                item.type_name()
            ),
        )),
    }
}

fn spec(path: &str) -> Option<&'static KeySpec> {
    KNOWN_KEYS.iter().find(|spec| spec.path == path)
}

fn is_section(name: &str) -> bool {
    KNOWN_KEYS.iter().any(|spec| spec.section == Some(name))
}

fn split(path: &str) -> (&str, Option<&str>) {
    match path.split_once('.') {
        Some((head, tail)) => (head, Some(tail)),
        None => (path, None),
    }
}

fn position_of(text: &str, table: &toml_edit::Table, name: &str) -> Option<Position> {
    table
        .key(name)
        .and_then(Key::span)
        .map(|span| Position::at_offset(text, span.start))
}

fn string(value: &Value) -> Result<&str, String> {
    value
        .as_str()
        .ok_or_else(|| "expected a string".to_string())
}

fn strings(value: &Value) -> Result<Vec<String>, String> {
    let message = || "expected an array of strings".to_string();
    value
        .as_array()
        .ok_or_else(message)?
        .iter()
        .map(|item| item.as_str().map(str::to_string).ok_or_else(message))
        .collect()
}

fn integer(value: &Value) -> Result<i64, String> {
    value
        .as_integer()
        .ok_or_else(|| "expected an integer".to_string())
}

fn u32_setting(value: &Value) -> Result<u32, String> {
    let number = integer(value)?;
    u32::try_from(number).map_err(|_| {
        if number < 0 {
            format!("must not be negative, not {number}")
        } else {
            // No floor here: the semantic pass owns the floor, and a range that claims 0 is
            // allowed while the next message demands at least 1 contradicts itself.
            format!("must fit in 32 bits, not {number}")
        }
    })
}

fn u64_setting(value: &Value) -> Result<u64, String> {
    let number = integer(value)?;
    u64::try_from(number).map_err(|_| format!("must not be negative, not {number}"))
}

fn socket_addr(value: &Value) -> Result<SocketAddr, String> {
    let text = string(value)?;
    text.parse()
        .map_err(|_| format!("must be an address like \"127.0.0.1:8080\", not {text:?}"))
}

fn origin(value: &Value) -> Result<Origin, String> {
    Origin::parse(string(value)?)
}

fn path(value: &Value) -> Result<PathBuf, String> {
    Ok(PathBuf::from(string(value)?))
}

fn set_backend(config: &mut Config, value: &Value) -> Result<(), String> {
    let text = string(value)?;
    config.backend = Backend::ALL
        .into_iter()
        .find(|backend| backend.as_str() == text)
        .ok_or_else(|| format!("must be stub or docker, not {text:?}"))?;
    Ok(())
}

fn set_control_listen(config: &mut Config, value: &Value) -> Result<(), String> {
    config.control_listen = socket_addr(value)?;
    Ok(())
}

fn set_control_origin(config: &mut Config, value: &Value) -> Result<(), String> {
    config.control_origin = origin(value)?;
    Ok(())
}

fn set_allowed_hosts(config: &mut Config, value: &Value) -> Result<(), String> {
    config.allowed_hosts = strings(value)?;
    Ok(())
}

fn set_owner(config: &mut Config, value: &Value) -> Result<(), String> {
    config.owner = Some(string(value)?.to_string());
    Ok(())
}

/// What this machine calls itself, reported as `machine_name` in `/api/health`.
///
/// The default is [`crate::config::LOCAL`], which is the reserved word that means "the machine whose page this is".
/// A machine with a real name sets it here so the report identifies it.
fn set_machine_name(config: &mut Config, value: &Value) -> Result<(), String> {
    let name = string(value)?;
    if let Some(problem) = crate::config::machine_name_problem(name) {
        return Err(problem);
    }
    config.machine_name = name.to_string();
    Ok(())
}

fn set_data_root(config: &mut Config, value: &Value) -> Result<(), String> {
    config.data_root = path(value)?;
    Ok(())
}

fn set_projects_root(config: &mut Config, value: &Value) -> Result<(), String> {
    config.projects_root = path(value)?;
    Ok(())
}

/// The image Holosmith owns and a project extends, which a session's container runs. A name Docker resolves, so an
/// empty string is not a typo this can catch — it is one Docker refuses with its own sentence, which is the honest
/// place for it.
fn set_base_image(config: &mut Config, value: &Value) -> Result<(), String> {
    let image = string(value)?;
    if image.trim().is_empty() {
        return Err("must name an image, not an empty string".to_string());
    }
    config.base_image = image.to_string();
    Ok(())
}

/// A limit of zero is not a limit: Docker reads `--cpus 0` and `--memory 0m` as "unlimited", which is the
/// opposite of what the key is for, so each of the three refuses it.
fn positive(value: &Value, what: &str) -> Result<u64, String> {
    let number = value
        .as_integer()
        .ok_or_else(|| "expected an integer".to_string())?;
    if number < 1 {
        return Err(format!("must be at least 1 {what}, not {number}"));
    }
    Ok(number as u64)
}

fn set_container_cpus(config: &mut Config, value: &Value) -> Result<(), String> {
    config.container_cpus = u32::try_from(positive(value, "cpu")?)
        .map_err(|_| "must fit in a 32-bit count of CPUs".to_string())?;
    Ok(())
}

fn set_container_memory_mb(config: &mut Config, value: &Value) -> Result<(), String> {
    config.container_memory_mb = positive(value, "MiB")?;
    Ok(())
}

fn set_container_pids(config: &mut Config, value: &Value) -> Result<(), String> {
    config.container_pids = positive(value, "process")?;
    Ok(())
}

fn set_docker_host(config: &mut Config, value: &Value) -> Result<(), String> {
    config.docker_host = Some(string(value)?.to_string());
    Ok(())
}

fn set_network_default(config: &mut Config, value: &Value) -> Result<(), String> {
    config.network_default = value
        .as_bool()
        .ok_or_else(|| "expected a boolean".to_string())?;
    Ok(())
}

fn set_max_live_sessions(config: &mut Config, value: &Value) -> Result<(), String> {
    config.max_live_sessions = u32_setting(value)?;
    Ok(())
}

fn set_project_backup(config: &mut Config, value: &Value) -> Result<(), String> {
    config.project_backup = value
        .as_bool()
        .ok_or_else(|| "expected a boolean".to_string())?;
    Ok(())
}

fn set_idle_stop_min(config: &mut Config, value: &Value) -> Result<(), String> {
    config.idle_stop_min = u64_setting(value)?;
    Ok(())
}

fn set_min_free_gb(config: &mut Config, value: &Value) -> Result<(), String> {
    config.min_free_gb = u64_setting(value)?;
    Ok(())
}

fn set_session_disk_soft_gb(config: &mut Config, value: &Value) -> Result<(), String> {
    config.session_disk_soft_gb = u64_setting(value)?;
    Ok(())
}

fn set_machine_build_cache_gb(config: &mut Config, value: &Value) -> Result<(), String> {
    config.machine_build_cache_gb = u64_setting(value)?;
    Ok(())
}

fn set_stopped_ttl_days(config: &mut Config, value: &Value) -> Result<(), String> {
    config.stopped_ttl_days = u64_setting(value)?;
    Ok(())
}

fn set_merge_targets(config: &mut Config, value: &Value) -> Result<(), String> {
    config.merge.targets = strings(value)?;
    Ok(())
}

fn set_publish_remotes(config: &mut Config, value: &Value) -> Result<(), String> {
    config.publish.remotes = strings(value)?;
    Ok(())
}

fn set_egress_allow(config: &mut Config, value: &Value) -> Result<(), String> {
    config.egress.allow = strings(value)?;
    Ok(())
}

fn set_subagent_timeout_ms(config: &mut Config, value: &Value) -> Result<(), String> {
    config.agent.subagent_timeout_ms = u64_setting(value)?;
    Ok(())
}

fn set_subagent_checkpoint_ms(config: &mut Config, value: &Value) -> Result<(), String> {
    config.agent.subagent_checkpoint_ms = u64_setting(value)?;
    Ok(())
}

fn set_skill_dirs(config: &mut Config, value: &Value) -> Result<(), String> {
    config.agent.skill_dirs = paths(value)?;
    Ok(())
}

fn set_prompt_dirs(config: &mut Config, value: &Value) -> Result<(), String> {
    config.agent.prompt_dirs = paths(value)?;
    Ok(())
}

fn paths(value: &Value) -> Result<Vec<PathBuf>, String> {
    Ok(strings(value)?.into_iter().map(PathBuf::from).collect())
}

fn set_linear_mcp(config: &mut Config, value: &Value) -> Result<(), String> {
    let text = string(value)?;
    let Some(mcp) = LinearMcp::parse(text) else {
        let words: Vec<&str> = LinearMcp::WORDS.iter().map(|(_, word)| *word).collect();
        return Err(format!("must be one of {}, not {text:?}", words.join(", ")));
    };
    config.linear.mcp = mcp;
    Ok(())
}

fn set_dictation_enabled(config: &mut Config, value: &Value) -> Result<(), String> {
    config.dictation.enabled = value
        .as_bool()
        .ok_or_else(|| "expected a boolean".to_string())?;
    Ok(())
}

fn set_dictation_language(config: &mut Config, value: &Value) -> Result<(), String> {
    let language = string(value)?;
    if let Some(problem) = language_problem(language) {
        return Err(problem);
    }
    config.dictation.language = language.to_string();
    Ok(())
}

fn set_dictation_gpu(config: &mut Config, value: &Value) -> Result<(), String> {
    let text = string(value)?;
    let Some(gpu) = DictationGpu::parse(text) else {
        let words: Vec<&str> = DictationGpu::WORDS.iter().map(|(_, word)| *word).collect();
        return Err(format!("must be one of {}, not {text:?}", words.join(", ")));
    };
    config.dictation.gpu = gpu;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    /// The key paths and value shapes `Config` serialises to, walked to leaves.
    fn struct_keys() -> BTreeMap<String, String> {
        let resolved = serde_json::to_value(Config::default())
            .expect("a Config holds only values JSON can carry");
        let mut keys = BTreeMap::new();
        walk_json(&resolved, "", &mut keys);
        keys
    }

    fn walk_json(value: &serde_json::Value, path: &str, keys: &mut BTreeMap<String, String>) {
        match value {
            serde_json::Value::Object(fields) => {
                for (name, field) in fields {
                    let path = if path.is_empty() {
                        name.clone()
                    } else {
                        format!("{path}.{name}")
                    };
                    // Map sections hold operator-chosen logical names, not fixed rows in `KNOWN_KEYS`; the config
                    // tests cover them directly instead of walking a default map's entries as if they were keys.
                    if path == "runtimes" {
                        assert!(field.is_object(), "{path} is not a table in Config");
                        continue;
                    }
                    walk_json(field, &path, keys);
                }
            }
            // An unset optional is a key with no value, not a missing key.
            serde_json::Value::Null => {
                keys.insert(path.to_string(), "unset".to_string());
            }
            other => {
                keys.insert(path.to_string(), json_shape(other).to_string());
            }
        }
    }

    /// The shape a JSON value has, named the way [`Kind`] names its TOML shape.
    fn json_shape(value: &serde_json::Value) -> &'static str {
        match value {
            serde_json::Value::String(_) => "string",
            serde_json::Value::Number(_) => "integer",
            serde_json::Value::Bool(_) => "boolean",
            serde_json::Value::Array(_) => "array of strings",
            serde_json::Value::Object(_) | serde_json::Value::Null => "not a value",
        }
    }

    /// The shape [`KNOWN_KEYS`] says a key is written in.
    fn table_shape(kind: Kind) -> &'static str {
        match kind {
            Kind::String => "string",
            Kind::Integer => "integer",
            Kind::Boolean => "boolean",
            Kind::StringArray => "array of strings",
        }
    }

    #[test]
    fn the_table_and_the_struct_agree_in_both_directions() {
        let struct_keys = struct_keys();
        let table_keys: BTreeMap<String, String> = KNOWN_KEYS
            .iter()
            .map(|spec| (spec.path.to_string(), table_shape(spec.kind).to_string()))
            .collect();

        let missing_row: Vec<&String> = struct_keys
            .keys()
            .filter(|path| !table_keys.contains_key(*path))
            .collect();
        assert!(
            missing_row.is_empty(),
            "these Config fields have no KeySpec row: {missing_row:?}"
        );

        let missing_field: Vec<&String> = table_keys
            .keys()
            .filter(|path| !struct_keys.contains_key(*path))
            .collect();
        assert!(
            missing_field.is_empty(),
            "these KeySpec rows name no Config field: {missing_field:?}"
        );

        for (path, table_shape) in &table_keys {
            let struct_shape = &struct_keys[path];
            assert!(
                struct_shape == table_shape || struct_shape == "unset",
                "{path} is a {struct_shape} in Config but a {table_shape} in the table"
            );
        }
    }

    #[test]
    fn every_section_a_row_names_is_reachable_by_that_name() {
        for spec in KNOWN_KEYS {
            let Some(section) = spec.section else {
                continue;
            };
            assert!(
                is_section(section),
                "{} names the section {section}, which no row resolves",
                spec.path
            );
            assert!(
                spec.path.starts_with(&format!("{section}.")),
                "{} is outside the section it names",
                spec.path
            );
        }
    }

    #[test]
    fn the_map_sections_are_config_tables_and_their_rows_are_not_fixed_keys() {
        let resolved = serde_json::to_value(Config::default()).expect("Config serialises");
        for section in MAP_SECTIONS {
            assert!(
                resolved
                    .get(section)
                    .is_some_and(serde_json::Value::is_object),
                "{section} is not a table on Config"
            );
            assert!(
                !is_section(section),
                "{section} is also a fixed-key section"
            );
        }
        assert_eq!(
            resolved["runtimes"][crate::runtime::DEFAULT_RUNTIME],
            serde_json::json!(crate::runtime::DEFAULT_RUNTIME)
        );
    }

    #[test]
    fn the_table_holds_the_documented_keys() {
        assert_eq!(KNOWN_KEYS.len(), 32);
    }

    #[test]
    fn a_setter_refuses_a_shape_the_walk_would_have_caught() {
        let mut config = Config::default();
        let integer = Value::from(3);
        let string = Value::from("three");
        assert_eq!(
            set_backend(&mut config, &integer),
            Err("expected a string".to_string())
        );
        assert_eq!(
            set_max_live_sessions(&mut config, &string),
            Err("expected an integer".to_string())
        );
        assert_eq!(
            set_allowed_hosts(&mut config, &string),
            Err("expected an array of strings".to_string())
        );
        assert_eq!(
            set_network_default(&mut config, &string),
            Err("expected a boolean".to_string())
        );
        assert_eq!(
            set_dictation_enabled(&mut config, &string),
            Err("expected a boolean".to_string())
        );
        assert_eq!(
            set_dictation_language(&mut config, &integer),
            Err("expected a string".to_string())
        );
        assert_eq!(
            set_dictation_gpu(&mut config, &integer),
            Err("expected a string".to_string())
        );
        assert_eq!(config, Config::default(), "a refused value changes nothing");
    }
}
