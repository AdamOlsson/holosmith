//! The updater's narrow read of the one config key that selects a Compose overlay.
//!
//! The updater deliberately carries no `holosmith-core` or TOML parser dependency, so this is a small adapter over
//! `[dictation] gpu` only: the core config parser remains the authority for every other key. An absent file or absent
//! key is the CPU stack; any other value, duplicate definition or unreadable file fails closed rather than guessing
//! CPU.

use std::path::Path;

/// Which tracked Compose overlay the update must pass to `docker compose`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComposeOverlay {
    None,
    Vulkan,
    Rocm,
}

/// Read `[dictation] gpu` from `path`: a missing file is the default `off` stack.
pub fn read(path: &Path) -> Result<ComposeOverlay, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ComposeOverlay::None);
        }
        Err(error) => {
            return Err(format!(
                "the updater could not read the config at {}: {error}",
                path.display()
            ));
        }
    };
    parse(path, &text)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Table {
    Root,
    Dictation,
    Other,
}

fn parse(path: &Path, text: &str) -> Result<ComposeOverlay, String> {
    let mut table = Table::Root;
    let mut seen_dictation_table = false;
    let mut seen_root_dictation = false;
    let mut seen_inline_dictation = false;
    let mut gpu: Option<&'static str> = None;
    for (index, raw_line) in text.lines().enumerate() {
        let line_number = index + 1;
        let line = strip_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            if line.starts_with("[[") {
                let inner = line
                    .strip_prefix("[[")
                    .and_then(|rest| rest.strip_suffix("]]"));
                if let Some(inner) = inner {
                    let name = parse_key_path(path, "table header", inner)?;
                    if name.first().map(String::as_str) == Some("dictation") {
                        return Err(format!(
                            "{}: [dictation] must be a table, not an array of tables",
                            path.display()
                        ));
                    }
                }
                table = Table::Other;
                continue;
            }
            let Some(name) = line
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
            else {
                return Err(format!(
                    "{}: line {line_number}: malformed table header {line:?}",
                    path.display()
                ));
            };
            let segments = parse_key_path(path, "table header", name)?;
            if segments.len() == 1 && segments[0] == "dictation" {
                if seen_dictation_table || seen_root_dictation {
                    return Err(format!(
                        "{}: [dictation] is defined more than once",
                        path.display()
                    ));
                }
                seen_dictation_table = true;
                table = Table::Dictation;
            } else {
                table = Table::Other;
            }
            continue;
        }
        match table {
            Table::Root => {
                let Some((key, value)) = line.split_once('=') else {
                    continue;
                };
                let segments = parse_key_path(path, "root key", key)?;
                if segments.first().map(String::as_str) != Some("dictation") {
                    continue;
                }
                if seen_dictation_table {
                    return Err(format!(
                        "{}: [dictation] is defined more than once",
                        path.display()
                    ));
                }
                if segments.len() == 1 {
                    if seen_root_dictation {
                        return Err(format!(
                            "{}: [dictation] is defined more than once",
                            path.display()
                        ));
                    }
                    seen_root_dictation = true;
                    seen_inline_dictation = true;
                    gpu = parse_inline_dictation(path, value, gpu)?;
                } else {
                    if seen_inline_dictation {
                        return Err(format!(
                            "{}: [dictation] is defined more than once",
                            path.display()
                        ));
                    }
                    seen_root_dictation = true;
                    if segments.len() == 2 && segments[1] == "gpu" {
                        if gpu.is_some() {
                            return Err(format!(
                                "{}: [dictation] gpu is set more than once",
                                path.display()
                            ));
                        }
                        let value = string_value(path, "[dictation] gpu", value)?;
                        gpu = Some(gpu_word(path, &value)?);
                    } else if segments.get(1).map(String::as_str) == Some("gpu") {
                        return Err(format!(
                            "{}: [dictation] gpu must be a string, not a nested table",
                            path.display()
                        ));
                    }
                }
            }
            Table::Dictation => {
                let Some((key, value)) = line.split_once('=') else {
                    return Err(format!(
                        "{}: [dictation] line {line_number} is not key = value: {line:?}",
                        path.display()
                    ));
                };
                let segments = parse_key_path(path, "[dictation] key", key)?;
                if segments.len() == 1 && segments[0] == "gpu" {
                    if gpu.is_some() {
                        return Err(format!(
                            "{}: [dictation] gpu is set more than once",
                            path.display()
                        ));
                    }
                    let value = string_value(path, "[dictation] gpu", value)?;
                    gpu = Some(gpu_word(path, &value)?);
                } else if segments.first().map(String::as_str) == Some("gpu") {
                    return Err(format!(
                        "{}: [dictation] gpu must be a string, not a nested table",
                        path.display()
                    ));
                }
            }
            Table::Other => {}
        }
    }
    Ok(match gpu {
        None | Some("off") => ComposeOverlay::None,
        Some("vulkan") => ComposeOverlay::Vulkan,
        Some("rocm") => ComposeOverlay::Rocm,
        Some(other) => {
            return Err(format!(
                "{}: [dictation] gpu is {other:?}, which is not one of \"off\", \"vulkan\" or \"rocm\"",
                path.display()
            ));
        }
    })
}

/// A TOML dotted key or table header path, with bare and quoted segments.
fn parse_key_path(path: &Path, context: &str, raw: &str) -> Result<Vec<String>, String> {
    let parts = split_top_level(path, context, raw, '.')?;
    let mut segments = Vec::with_capacity(parts.len());
    for part in parts {
        let segment = part.trim();
        if segment.is_empty() {
            return Err(format!(
                "{}: {context} has an empty key segment: {raw:?}",
                path.display()
            ));
        }
        if segment.starts_with('"') || segment.starts_with('\'') {
            segments.push(string_value(path, context, segment)?);
        } else if segment
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
        {
            segments.push(segment.to_string());
        } else {
            return Err(format!(
                "{}: {context} has an invalid key segment {segment:?}",
                path.display()
            ));
        }
    }
    Ok(segments)
}

fn parse_inline_dictation(
    path: &Path,
    value: &str,
    current: Option<&'static str>,
) -> Result<Option<&'static str>, String> {
    let trimmed = value.trim();
    let Some(inner) = trimmed
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
    else {
        return Err(format!(
            "{}: [dictation] must be a table or inline table, not {trimmed:?}",
            path.display()
        ));
    };
    if inner.trim().is_empty() {
        return Ok(current);
    }
    let mut gpu = current;
    for pair in split_top_level(path, "[dictation] inline table", inner, ',')? {
        let Some((key, value)) = pair.split_once('=') else {
            return Err(format!(
                "{}: [dictation] inline table entry {pair:?} is not key = value",
                path.display()
            ));
        };
        let segments = parse_key_path(path, "[dictation] inline table", key)?;
        if segments.len() == 1 && segments[0] == "gpu" {
            if gpu.is_some() {
                return Err(format!(
                    "{}: [dictation] gpu is set more than once",
                    path.display()
                ));
            }
            let value = string_value(path, "[dictation] gpu", value)?;
            gpu = Some(gpu_word(path, &value)?);
        } else if segments.first().map(String::as_str) == Some("gpu") {
            return Err(format!(
                "{}: [dictation] gpu must be a string, not a nested table",
                path.display()
            ));
        }
    }
    Ok(gpu)
}

fn gpu_word(path: &Path, value: &str) -> Result<&'static str, String> {
    match value {
        "off" => Ok("off"),
        "vulkan" => Ok("vulkan"),
        "rocm" => Ok("rocm"),
        other => Err(format!(
            "{}: [dictation] gpu is {other:?}, which is not one of \"off\", \"vulkan\" or \"rocm\": fix the value or \
             remove it so the updater can select the CPU stack",
            path.display()
        )),
    }
}

fn string_value(path: &Path, key: &str, raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        let inner = &raw[1..raw.len() - 1];
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(other) => {
                        return Err(format!(
                            "{}: {key} has an unsupported escape \\{other}",
                            path.display()
                        ));
                    }
                    None => {
                        return Err(format!(
                            "{}: {key} ends in an incomplete escape",
                            path.display()
                        ));
                    }
                }
            } else if ch == '"' {
                return Err(format!(
                    "{}: {key} has an unescaped quote: {raw:?}",
                    path.display()
                ));
            } else {
                out.push(ch);
            }
        }
        Ok(out)
    } else if raw.len() >= 2 && raw.starts_with('\'') && raw.ends_with('\'') {
        let inner = &raw[1..raw.len() - 1];
        if inner.contains('\'') {
            return Err(format!(
                "{}: {key} has an unescaped quote: {raw:?}",
                path.display()
            ));
        }
        Ok(inner.to_string())
    } else {
        Err(format!(
            "{}: {key} must be a quoted string, not {raw:?}",
            path.display()
        ))
    }
}

fn strip_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, ch) in line.char_indices() {
        match quote {
            Some(q) => {
                if q == '"' && escaped {
                    escaped = false;
                } else if q == '"' && ch == '\\' {
                    escaped = true;
                } else if ch == q {
                    quote = None;
                }
            }
            None => {
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                } else if ch == '#' {
                    return &line[..index];
                }
            }
        }
    }
    line
}

fn split_top_level<'a>(
    path: &Path,
    context: &str,
    inner: &'a str,
    delimiter: char,
) -> Result<Vec<&'a str>, String> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut depth = 0_i32;
    for (index, ch) in inner.char_indices() {
        match quote {
            Some(q) => {
                if q == '"' && escaped {
                    escaped = false;
                } else if q == '"' && ch == '\\' {
                    escaped = true;
                } else if ch == q {
                    quote = None;
                }
            }
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '{' | '[' => depth += 1,
                '}' | ']' => {
                    depth -= 1;
                    if depth < 0 {
                        return Err(format!(
                            "{}: {context} has unbalanced brackets",
                            path.display()
                        ));
                    }
                }
                c if c == delimiter && depth == 0 => {
                    parts.push(&inner[start..index]);
                    start = index + ch.len_utf8();
                }
                _ => {}
            },
        }
    }
    if quote.is_some() || depth != 0 {
        return Err(format!(
            "{}: {context} has an unterminated string or bracket",
            path.display()
        ));
    }
    parts.push(&inner[start..]);
    if parts.iter().any(|part| part.trim().is_empty()) {
        return Err(format!("{}: {context} has an empty entry", path.display()));
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn scratch(label: &str, body: Option<&str>) -> PathBuf {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "holosmith-updater-config-{label}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let path = dir.join("config.toml");
        if let Some(body) = body {
            std::fs::write(&path, body).expect("config written");
        }
        path
    }

    #[test]
    fn a_missing_file_or_absent_key_is_the_cpu_stack() {
        let missing = scratch("missing", None);
        assert_eq!(read(&missing), Ok(ComposeOverlay::None));
        let _ = std::fs::remove_dir_all(missing.parent().expect("parent"));

        for body in [
            "",
            "owner = \"operator\"\n",
            "[dictation]\nenabled = true\nlanguage = \"en\"\n",
            "[dictation]\ngpu = \"off\"\n",
        ] {
            let path = scratch("off", Some(body));
            assert_eq!(read(&path), Ok(ComposeOverlay::None), "{body:?}");
            let _ = std::fs::remove_dir_all(path.parent().expect("parent"));
        }
    }

    #[test]
    fn the_two_gpu_words_select_their_overlays() {
        for (word, overlay) in [
            ("vulkan", ComposeOverlay::Vulkan),
            ("rocm", ComposeOverlay::Rocm),
        ] {
            let path = scratch(word, Some(&format!("[dictation]\ngpu = \"{word}\"\n")));
            assert_eq!(read(&path), Ok(overlay));
            let _ = std::fs::remove_dir_all(path.parent().expect("parent"));
        }
    }

    #[test]
    fn inline_tables_comments_and_whitespace_are_read() {
        for body in [
            "dictation = { gpu = \"vulkan\" }\n",
            "dictation = { enabled = true, gpu = 'rocm', language = \"en\" }\n",
            "[dictation] # the dictation table\ngpu = \"vulkan\" # comment\n",
            "  [dictation]\n  gpu   =   \"rocm\"  \n",
        ] {
            let expected = if body.contains("rocm") {
                ComposeOverlay::Rocm
            } else {
                ComposeOverlay::Vulkan
            };
            let path = scratch("inline", Some(body));
            assert_eq!(read(&path), Ok(expected), "{body:?}");
            let _ = std::fs::remove_dir_all(path.parent().expect("parent"));
        }
        let path = scratch(
            "other-table",
            Some("[other]\ngpu = \"rocm\"\n[dictation]\ngpu = \"off\"\n"),
        );
        assert_eq!(read(&path), Ok(ComposeOverlay::None));
        let _ = std::fs::remove_dir_all(path.parent().expect("parent"));
    }

    #[test]
    fn dotted_keys_and_quoted_table_headers_are_read() {
        for body in [
            "dictation.gpu = \"vulkan\"\n",
            "dictation.gpu = 'rocm'\n",
            "dictation.language = \"en\"\ndictation.gpu = \"vulkan\" # comment\n",
            "\"dictation\".gpu = \"vulkan\"\n",
            "[\"dictation\"]\ngpu = \"vulkan\"\n",
            "['dictation'] # quoted table header\ngpu = 'rocm'\n",
            "  [ \"dictation\" ]  \n  gpu = \"vulkan\"  \n",
        ] {
            let expected = if body.contains("rocm") {
                ComposeOverlay::Rocm
            } else {
                ComposeOverlay::Vulkan
            };
            let path = scratch("dotted", Some(body));
            assert_eq!(read(&path), Ok(expected), "{body:?}");
            let _ = std::fs::remove_dir_all(path.parent().expect("parent"));
        }
    }

    #[test]
    fn unknown_malformed_duplicate_and_unreadable_values_fail_closed() {
        for body in [
            "[dictation]\ngpu = \"cuda\"\n",
            "[dictation]\ngpu = 1\n",
            "[dictation]\ngpu = \"vulkan\n",
            "[dictation]\ngpu = \"vulkan\"\ngpu = \"rocm\"\n",
            "dictation = { gpu = \"vulkan\", gpu = \"rocm\" }\n",
            "dictation = { gpu = \"cuda\" }\n",
            "dictation = \"vulkan\"\n",
            "dictation.gpu = \"cuda\"\n",
            "dictation.gpu = \"vulkan\"\ndictation.gpu = \"rocm\"\n",
            "[\"dictation\"]\ngpu = \"cuda\"\n",
            "[\"dictation\"]\ngpu = \"vulkan\"\n[\"dictation\"]\ngpu = \"rocm\"\n",
            "dictation.gpu = \"vulkan\"\n[dictation]\ngpu = \"vulkan\"\n",
            "dictation = { gpu = \"vulkan\" }\ndictation.gpu = \"vulkan\"\n",
            "[dictation]\ngpu = \"vulkan\"\n[dictation]\ngpu = \"rocm\"\n",
            "dictation = { gpu = \"vulkan\" }\n[dictation]\ngpu = \"vulkan\"\n",
        ] {
            let path = scratch("bad", Some(body));
            let error = read(&path).expect_err("must fail closed");
            assert!(
                error.contains("dictation"),
                "the error does not name the key: {error}"
            );
            assert!(
                error.contains(&path.display().to_string()),
                "the error does not name the path: {error}"
            );
            let _ = std::fs::remove_dir_all(path.parent().expect("parent"));
        }
        let dir = scratch("unreadable", None);
        std::fs::create_dir_all(&dir).expect("config path as a directory");
        let error = read(&dir).expect_err("a directory is unreadable as a config");
        assert!(error.contains(&dir.display().to_string()), "{error}");
        let _ = std::fs::remove_dir_all(dir.parent().expect("parent"));
    }
}
