//! `config show`: the resolved config as TOML, driven by the same key table as the walk.
//!
//! Unset optionals are a comment, never an omission: TOML has no null, and a key that
//! disappears is the silent fallback this story exists to prevent (ADR-0006).

use std::fmt;

use serde_json::Value;

use super::schema::{KNOWN_KEYS, MAP_SECTIONS};
use super::{Config, LoadedConfig};

/// Why the resolved config could not be written as TOML.
///
/// The one value `Config` holds that TOML cannot spell is a path that is not UTF-8, and no
/// config file can produce one (TOML is UTF-8). the `--data-dir` takes a `PathBuf`, so
/// the day it exists the answer has to be an error and not a panic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderError {
    NotUtf8Path,
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a path in the config is not UTF-8, which TOML cannot carry")
    }
}

/// The resolved config as TOML, one key per line, flat keys first.
pub fn render(config: &Config) -> Result<String, RenderError> {
    let resolved = serde_json::to_value(config).map_err(|_| RenderError::NotUtf8Path)?;
    let mut out = String::new();
    let mut section: Option<&str> = None;
    for spec in KNOWN_KEYS {
        if spec.section != section {
            if let Some(name) = spec.section {
                out.push('\n');
                out.push_str(&format!("[{name}]\n"));
            }
            section = spec.section;
        }
        let key = field(spec.path);
        match lookup(&resolved, spec.path).and_then(toml_value) {
            Some(text) => out.push_str(&format!("{key} = {text}\n")),
            None => out.push_str(&format!("# {key} unset\n")),
        }
    }
    for section in MAP_SECTIONS {
        out.push('\n');
        out.push_str(&format!("[{section}]\n"));
        match section {
            "runtimes" => {
                for (logical, host) in &config.runtimes {
                    out.push_str(&format!("{} = {}\n", logical.as_str(), quoted(host)));
                }
            }
            "devices" => {
                for (logical, binding) in &config.devices {
                    let mut fields = vec![format!(
                        "path = {}",
                        quoted(binding.path.to_str().ok_or(RenderError::NotUtf8Path)?)
                    )];
                    if let Some(gid) = binding.gid {
                        fields.push(format!("gid = {gid}"));
                    }
                    if let Some(projects) = &binding.projects {
                        let list = projects
                            .iter()
                            .map(|project| quoted(project))
                            .collect::<Vec<_>>()
                            .join(", ");
                        fields.push(format!("projects = [{list}]"));
                    }
                    out.push_str(&format!(
                        "{} = {{ {} }}\n",
                        logical.as_str(),
                        fields.join(", ")
                    ));
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// What one name resolves to, in the three arms `config get` answers.
///
/// The third arm is not a fourth: a name the file may not hold and a name the file holds with no value are the two
/// ways a script's question has no answer, and they are told apart because the sentences a reader needs are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolved {
    /// The key's value, as `config show` writes it but with a string's quotes left off: one shell word a script
    /// can take.
    Value(String),
    /// A key the file may hold, with nothing resolved: an optional that is unset.
    Unset,
    /// Not a key the file may hold at all.
    Unknown,
}

/// One key's resolved value — the reader behind `config get`.
///
/// **One table and one resolution, not a second resolver.** The name is checked against `KNOWN_KEYS`, so a name
/// this answers is a name `config show` writes and the config file may hold, and the value is [`Config`]'s own after
/// the file and the defaults were merged — which is the value `render` writes, read back rather than re-derived. Only
/// a string's quotes are dropped, because a script's `$(…)` wants the path and not TOML's spelling of it.
pub fn resolved(config: &Config, path: &str) -> Result<Resolved, RenderError> {
    if !KNOWN_KEYS.iter().any(|spec| spec.path == path) {
        return Ok(Resolved::Unknown);
    }
    let value = serde_json::to_value(config).map_err(|_| RenderError::NotUtf8Path)?;
    Ok(match lookup(&value, path) {
        Some(serde_json::Value::String(text)) => Resolved::Value(text.clone()),
        Some(value) => match toml_value(value) {
            Some(text) => Resolved::Value(text),
            // An object is a section rather than a key, and `KNOWN_KEYS` never names one; a null is the unset
            // optional.
            None => Resolved::Unset,
        },
        None => Resolved::Unset,
    })
}

/// `config show`: the path and the source, then the resolved config. The comments keep the
/// output valid TOML, so a `config show` body re-reads as the same value.
pub fn render_show(loaded: &LoadedConfig) -> Result<String, RenderError> {
    Ok(format!(
        "# config_path: {}\n# config_source: {}\n{}",
        escaped(&loaded.path.display().to_string()),
        loaded.source.as_str(),
        render(&loaded.config)?
    ))
}

fn field(path: &str) -> &str {
    match path.rsplit_once('.') {
        Some((_, field)) => field,
        None => path,
    }
}

/// The resolved value at a dotted path, if it is in `value`.
fn lookup<'value>(value: &'value Value, path: &str) -> Option<&'value Value> {
    path.split('.')
        .try_fold(value, |value, part| value.get(part))
}

/// The TOML text for one resolved value. `None` is a key with no value: unset, or a shape
/// this renderer cannot spell, which the agreement test refuses to let exist.
fn toml_value(value: &Value) -> Option<String> {
    Some(match value {
        Value::String(text) => quoted(text),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        Value::Array(items) => {
            let items: Option<Vec<String>> = items.iter().map(toml_value).collect();
            format!("[{}]", items?.join(", "))
        }
        Value::Object(_) | Value::Null => return None,
    })
}

/// A basic TOML string: quotes, backslashes and the control characters TOML escapes.
fn quoted(text: &str) -> String {
    format!("\"{}\"", escaped(text))
}

/// `text` with every character that could end the value or the comment line it sits in
/// written as an escape.
///
/// A TOML comment ends at a newline and may not hold control characters, so a `--config`
/// path with a newline in it must not be pasted into the header unescaped: the output would
/// stop being TOML.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            character if character.is_control() => {
                out.push_str(&format!("\\u{:04X}", u32::from(character)));
            }
            character => out.push(character),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::config::validate_text;

    fn rendered(config: &Config) -> String {
        render(config).expect("a config read from a file renders")
    }

    /// The golden file with the one value this build decides filled in: `<version>` is this binary's version, which
    /// the default `base_image` tag carries. Every other byte is the independent copy of the key set.
    ///
    /// The version is substituted rather than written out for the reason `VERSION` exists: a bump is one line in one
    /// file, and a fixture holding the number would be a second file a bump had to edit — the thing that made a bump
    /// touch a test.
    fn golden() -> String {
        include_str!("../../../holosmith-cli/tests/golden/config-default.toml")
            .replace("<version>", crate::VERSION)
    }

    #[test]
    fn the_defaults_render_byte_identically_to_the_golden_file() {
        assert_eq!(rendered(&Config::default()), golden());
    }

    #[test]
    fn show_puts_the_path_and_the_source_above_the_config() {
        let loaded = LoadedConfig::defaults(Path::new("/etc/holosmith/config.toml"));
        let shown = render_show(&loaded).expect("a UTF-8 path renders");
        assert_eq!(
            shown.lines().take(2).collect::<Vec<_>>(),
            [
                "# config_path: /etc/holosmith/config.toml",
                "# config_source: defaults"
            ]
        );
        assert!(shown.ends_with(&rendered(&Config::default())));
    }

    #[test]
    fn a_path_with_a_newline_in_the_header_keeps_the_output_valid_toml() {
        let loaded = LoadedConfig::defaults(Path::new("/tmp/a\r\nb.toml"));
        let shown = render_show(&loaded).expect("a UTF-8 path renders");
        assert_eq!(
            shown.lines().next(),
            Some("# config_path: /tmp/a\\r\\nb.toml")
        );
        validate_text(Path::new("shown.toml"), &shown)
            .expect("a path with a newline in it must not break the document");
    }

    #[test]
    fn a_path_that_is_not_utf8_is_an_error_and_not_a_panic() {
        let config = Config {
            data_root: PathBuf::from(OsString::from_vec(b"/var/\xff".to_vec())),
            ..Config::default()
        };
        assert_eq!(render(&config), Err(RenderError::NotUtf8Path));
    }

    #[test]
    fn the_rendered_config_reads_back_as_the_same_value() {
        let config = Config {
            max_live_sessions: 5,
            owner: Some("me@example.com".to_string()),
            merge: crate::config::Merge {
                targets: vec!["develop".to_string()],
            },
            egress: crate::config::Egress {
                allow: vec!["crates.io".to_string()],
            },
            linear: crate::config::Linear {
                mcp: crate::config::LinearMcp::Write,
            },
            dictation: crate::config::Dictation {
                enabled: true,
                language: "auto".to_string(),
                gpu: crate::dictation::DictationGpu::Vulkan,
            },
            ..Config::default()
        };
        // Every flat key comes before the first table header, or TOML puts it in the table.
        let rendered = rendered(&config);
        let reparsed = validate_text(Path::new("rendered.toml"), &rendered)
            .expect("the rendered config is valid TOML and a valid config");
        assert_eq!(reparsed, config);
    }

    #[test]
    fn map_sections_render_and_round_trip_devices_with_and_without_optional_fields() {
        let mut config = Config::default();
        config.runtimes.insert(
            crate::runtime::RuntimeName::parse("sysbox").expect("valid logical runtime"),
            "sysbox-runc".to_string(),
        );
        config.devices.insert(
            crate::device::DeviceName::parse("esp32").expect("valid logical device"),
            crate::device::DeviceBinding::new("/dev/ttyUSB0")
                .gid(993)
                .restricted_to(vec!["demo".to_string()]),
        );
        config.devices.insert(
            crate::device::DeviceName::parse("camera").expect("valid logical device"),
            crate::device::DeviceBinding::new("/dev/video0"),
        );
        let rendered = rendered(&config);
        assert!(
            rendered.contains("[runtimes]\nrunc = \"runc\"\nsysbox = \"sysbox-runc\"\n"),
            "{rendered}"
        );
        assert!(
            rendered.contains(
                "esp32 = { path = \"/dev/ttyUSB0\", gid = 993, projects = [\"demo\"] }\n"
            ),
            "{rendered}"
        );
        assert!(
            rendered.contains("camera = { path = \"/dev/video0\" }\n"),
            "{rendered}"
        );
        let reparsed = validate_text(Path::new("rendered.toml"), &rendered)
            .expect("the rendered config is valid TOML and a valid config");
        assert_eq!(reparsed, config);
    }

    #[test]
    fn every_unset_optional_is_a_comment_and_not_an_omission() {
        let rendered = rendered(&Config::default());
        for key in ["owner", "docker_host"] {
            assert!(
                rendered.contains(&format!("# {key} unset\n")),
                "{key} is missing from:\n{rendered}"
            );
        }
    }

    #[test]
    fn a_set_optional_renders_as_a_value() {
        let config = Config {
            docker_host: Some("unix:///run/user/1000/docker.sock".to_string()),
            ..Config::default()
        };
        let rendered = rendered(&config);
        assert!(
            rendered.contains("docker_host = \"unix:///run/user/1000/docker.sock\"\n"),
            "{rendered}"
        );
        assert!(!rendered.contains("# docker_host unset"), "{rendered}");
    }

    #[test]
    fn strings_are_escaped_so_the_output_stays_valid_toml() {
        assert_eq!(quoted("plain"), "\"plain\"");
        assert_eq!(quoted("a\"b"), "\"a\\\"b\"");
        assert_eq!(quoted("a\\b"), "\"a\\\\b\"");
        assert_eq!(quoted("a\tb"), "\"a\\tb\"");
        assert_eq!(quoted("a\u{7}b"), "\"a\\u0007b\"");
        assert_eq!(quoted("plain\nline"), "\"plain\\nline\"");
    }
}
