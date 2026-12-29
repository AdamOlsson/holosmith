//! Deterministic metrics for one archived pi v3 or flattened subagent JSONL transcript file.
//!
//! This pass is numbers only and never rewrites, shortens or summarizes the transcript. It streams one JSON
//! object per line, ignores record kinds it does not know, counts malformed/truncated lines, and sums token,
//! cost and duration counters into one [`MetricsRow`] per file. Pi v3 records keep their payload under
//! `message`; flattened child-transcript records use `recordType` and may carry fields top-level or nested.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use super::scan::ArchiveFile;

/// One file's deterministic metrics row.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricsRow {
    pub archive: String,
    pub file: String,
    pub sha256: String,
    pub container_path: String,
    pub bytes: u64,
    pub turns: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub reasoning_tokens: u64,
    pub total_tokens: u64,
    pub cost_usd: f64,
    pub active_ms: u64,
    pub elapsed_ms: u64,
    pub tool_calls: u64,
    pub tool_counts: BTreeMap<String, u64>,
    pub errors: u64,
    pub malformed_lines: u64,
}

/// Parse `bytes` for `file` into one deterministic metrics row.
pub fn metrics_for(file: &ArchiveFile, bytes: &[u8]) -> MetricsRow {
    let mut row = MetricsRow {
        archive: file.archive.clone(),
        file: file.file.clone(),
        sha256: file.sha256.clone(),
        container_path: file.container_path.clone(),
        bytes: file.bytes,
        turns: 0,
        input_tokens: 0,
        output_tokens: 0,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        reasoning_tokens: 0,
        total_tokens: 0,
        cost_usd: 0.0,
        active_ms: 0,
        elapsed_ms: 0,
        tool_calls: 0,
        tool_counts: BTreeMap::new(),
        errors: 0,
        malformed_lines: 0,
    };
    let mut earliest: Option<i64> = None;
    let mut latest: Option<i64> = None;
    let mut tools = ToolTracker::default();
    for line in bytes.split(|byte| *byte == b'\n') {
        let line = line.trim_ascii();
        if line.is_empty() {
            continue;
        }
        let Ok(text) = std::str::from_utf8(line) else {
            row.malformed_lines = row.malformed_lines.saturating_add(1);
            continue;
        };
        let value: Value = match serde_json::from_str(text) {
            Ok(value) => value,
            Err(_) => {
                row.malformed_lines = row.malformed_lines.saturating_add(1);
                continue;
            }
        };
        let Some(object) = value.as_object() else {
            row.malformed_lines = row.malformed_lines.saturating_add(1);
            continue;
        };
        let timestamp = line_timestamp(object);
        if let Some(timestamp) = timestamp {
            earliest = Some(earliest.map_or(timestamp, |held| held.min(timestamp)));
            latest = Some(latest.map_or(timestamp, |held| held.max(timestamp)));
        }
        let record_type = object
            .get("recordType")
            .and_then(Value::as_str)
            .or_else(|| object.get("type").and_then(Value::as_str));
        match record_type {
            Some("message") => apply_message(&mut row, &mut tools, object),
            Some("tool_start") => apply_tool_start(&mut row, &mut tools, object, timestamp),
            Some("tool_end") => apply_tool_end(&mut row, &mut tools, object, timestamp),
            _ => {}
        }
    }
    for (id, duration) in &tools.durations {
        if !tools.message_durations.contains(id) {
            row.active_ms = row.active_ms.saturating_add(*duration);
        }
    }
    if let (Some(first), Some(last)) = (earliest, latest) {
        row.elapsed_ms = u64::try_from(last.saturating_sub(first).max(0)).unwrap_or(u64::MAX);
    }
    row
}

#[derive(Default)]
struct ToolTracker {
    seen: BTreeSet<String>,
    starts: BTreeMap<String, i64>,
    durations: BTreeMap<String, u64>,
    message_durations: BTreeSet<String>,
    errored: BTreeSet<String>,
}

fn message_value<'a>(
    nested: Option<&'a Map<String, Value>>,
    record: &'a Map<String, Value>,
    key: &str,
) -> Option<&'a Value> {
    nested
        .and_then(|message| message.get(key))
        .filter(|value| !value.is_null())
        .or_else(|| record.get(key).filter(|value| !value.is_null()))
}

fn apply_message(row: &mut MetricsRow, tools: &mut ToolTracker, record: &Map<String, Value>) {
    let nested = record.get("message").and_then(Value::as_object);
    let role = message_value(nested, record, "role").and_then(Value::as_str);
    let usage_primary = nested
        .and_then(|message| message.get("usage"))
        .and_then(Value::as_object);
    let usage_fallback = record.get("usage").and_then(Value::as_object);
    match role {
        Some("assistant") => {
            apply_assistant(row, tools, nested, record, usage_primary, usage_fallback)
        }
        Some("toolResult") | Some("tool_result") => {
            apply_tool_result(row, tools, nested, record, usage_primary, usage_fallback)
        }
        _ => {}
    }
}

fn apply_assistant(
    row: &mut MetricsRow,
    tools: &mut ToolTracker,
    nested: Option<&Map<String, Value>>,
    record: &Map<String, Value>,
    usage_primary: Option<&Map<String, Value>>,
    usage_fallback: Option<&Map<String, Value>>,
) {
    row.turns = row.turns.saturating_add(1);
    if let Some(duration) = nonneg_ms(message_value(nested, record, "durationMs")) {
        row.active_ms = row.active_ms.saturating_add(duration);
    }
    add_usage(row, usage_primary, usage_fallback);
    if let Some(content) = message_value(nested, record, "content").and_then(Value::as_array) {
        for item in content {
            let Some(item) = item.as_object() else {
                continue;
            };
            if !matches!(
                item.get("type").and_then(Value::as_str),
                Some("toolCall" | "tool_call" | "tool-call")
            ) {
                continue;
            }
            let id = item.get("id").and_then(Value::as_str);
            let name = item.get("name").and_then(Value::as_str);
            count_tool_call(row, tools, id, name);
        }
    }
    if message_value(nested, record, "stopReason").and_then(Value::as_str) == Some("error") {
        row.errors = row.errors.saturating_add(1);
    }
}

fn apply_tool_result(
    row: &mut MetricsRow,
    tools: &mut ToolTracker,
    nested: Option<&Map<String, Value>>,
    record: &Map<String, Value>,
    usage_primary: Option<&Map<String, Value>>,
    usage_fallback: Option<&Map<String, Value>>,
) {
    let tool_call_id = message_value(nested, record, "toolCallId").and_then(Value::as_str);
    if let Some(duration) = nonneg_ms(message_value(nested, record, "durationMs")) {
        row.active_ms = row.active_ms.saturating_add(duration);
        if let Some(id) = tool_call_id {
            tools.message_durations.insert(id.to_string());
        }
    }
    add_usage(row, usage_primary, usage_fallback);
    let failed = nested
        .and_then(|message| message.get("isError"))
        .and_then(Value::as_bool)
        == Some(true)
        || record.get("isError").and_then(Value::as_bool) == Some(true);
    if failed {
        count_tool_error(row, tools, tool_call_id);
    }
}

fn apply_tool_start(
    row: &mut MetricsRow,
    tools: &mut ToolTracker,
    record: &Map<String, Value>,
    timestamp: Option<i64>,
) {
    let id = record.get("toolCallId").and_then(Value::as_str);
    let name = record
        .get("toolName")
        .and_then(Value::as_str)
        .or_else(|| record.get("name").and_then(Value::as_str));
    count_tool_call(row, tools, id, name);
    if let (Some(id), Some(timestamp)) = (id, timestamp) {
        tools.starts.entry(id.to_string()).or_insert(timestamp);
    }
}

fn apply_tool_end(
    row: &mut MetricsRow,
    tools: &mut ToolTracker,
    record: &Map<String, Value>,
    timestamp: Option<i64>,
) {
    let id = record.get("toolCallId").and_then(Value::as_str);
    let name = record
        .get("toolName")
        .and_then(Value::as_str)
        .or_else(|| record.get("name").and_then(Value::as_str));
    if let Some(id) = id
        && !tools.seen.contains(id)
    {
        count_tool_call(row, tools, Some(id), name);
    }
    if record.get("isError").and_then(Value::as_bool) == Some(true) {
        count_tool_error(row, tools, id);
    }
    if let Some(id) = id
        && let Some(end) = timestamp
        && let Some(start) = tools.starts.remove(id)
    {
        let duration = u64::try_from(end.saturating_sub(start).max(0)).unwrap_or(u64::MAX);
        tools.durations.entry(id.to_string()).or_insert(duration);
    }
}

fn count_tool_call(
    row: &mut MetricsRow,
    tools: &mut ToolTracker,
    id: Option<&str>,
    name: Option<&str>,
) {
    if let Some(id) = id
        && !tools.seen.insert(id.to_string())
    {
        return;
    }
    row.tool_calls = row.tool_calls.saturating_add(1);
    if let Some(name) = name.filter(|name| !name.is_empty()) {
        let count = row.tool_counts.entry(name.to_string()).or_insert(0);
        *count = count.saturating_add(1);
    }
}

fn count_tool_error(row: &mut MetricsRow, tools: &mut ToolTracker, id: Option<&str>) {
    if let Some(id) = id
        && !tools.errored.insert(id.to_string())
    {
        return;
    }
    row.errors = row.errors.saturating_add(1);
}

fn add_usage(
    row: &mut MetricsRow,
    primary: Option<&Map<String, Value>>,
    fallback: Option<&Map<String, Value>>,
) {
    if primary.is_none() && fallback.is_none() {
        return;
    }
    let input = usage_field(primary, fallback, &["input", "inputTokens"]).unwrap_or(0);
    let output = usage_field(primary, fallback, &["output", "outputTokens"]).unwrap_or(0);
    let cache_read = usage_field(primary, fallback, &["cacheRead", "cacheReadTokens"]).unwrap_or(0);
    let cache_write =
        usage_field(primary, fallback, &["cacheWrite", "cacheWriteTokens"]).unwrap_or(0);
    let reasoning = usage_field(primary, fallback, &["reasoning", "reasoningTokens"]).unwrap_or(0);
    row.input_tokens = row.input_tokens.saturating_add(input);
    row.output_tokens = row.output_tokens.saturating_add(output);
    row.cache_read_tokens = row.cache_read_tokens.saturating_add(cache_read);
    row.cache_write_tokens = row.cache_write_tokens.saturating_add(cache_write);
    row.reasoning_tokens = row.reasoning_tokens.saturating_add(reasoning);
    let total = usage_field(primary, fallback, &["totalTokens", "total"]).unwrap_or_else(|| {
        input
            .saturating_add(output)
            .saturating_add(cache_read)
            .saturating_add(cache_write)
    });
    row.total_tokens = row.total_tokens.saturating_add(total);
    let cost = cost_field(primary, fallback).unwrap_or(0.0);
    if cost.is_finite() {
        row.cost_usd += cost;
    }
}

fn usage_field(
    primary: Option<&Map<String, Value>>,
    fallback: Option<&Map<String, Value>>,
    keys: &[&str],
) -> Option<u64> {
    for source in [primary, fallback].into_iter().flatten() {
        for key in keys {
            if let Some(value) = source.get(*key).and_then(number_u64) {
                return Some(value);
            }
        }
    }
    None
}

fn cost_field(
    primary: Option<&Map<String, Value>>,
    fallback: Option<&Map<String, Value>>,
) -> Option<f64> {
    for source in [primary, fallback].into_iter().flatten() {
        if source.get("cost").is_some_and(|cost| !cost.is_null())
            && let Some(cost) = usage_cost(source)
        {
            return Some(cost);
        }
    }
    None
}

fn usage_cost(usage: &Map<String, Value>) -> Option<f64> {
    let cost = usage.get("cost")?;
    if let Some(number) = cost.as_f64() {
        return number.is_finite().then_some(number);
    }
    let cost = cost.as_object()?;
    if let Some(total) = cost.get("total").and_then(Value::as_f64)
        && total.is_finite()
    {
        return Some(total);
    }
    let sum = ["input", "output", "cacheRead", "cacheWrite"]
        .into_iter()
        .filter_map(|key| cost.get(key).and_then(Value::as_f64))
        .filter(|value| value.is_finite())
        .sum();
    Some(sum)
}

fn number_u64(value: &Value) -> Option<u64> {
    match value {
        Value::Number(number) => number
            .as_u64()
            .or_else(|| number.as_i64().and_then(|value| u64::try_from(value).ok()))
            .or_else(|| {
                number
                    .as_f64()
                    .filter(|value| value.is_finite() && *value >= 0.0)
                    .map(|value| value.trunc() as u64)
            }),
        _ => None,
    }
}

fn nonneg_ms(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Number(number) => number
            .as_u64()
            .or_else(|| number.as_i64().and_then(|value| u64::try_from(value).ok()))
            .or_else(|| {
                number
                    .as_f64()
                    .filter(|value| value.is_finite() && *value >= 0.0)
                    .map(|value| value.round() as u64)
            }),
        _ => None,
    }
}

fn line_timestamp(object: &Map<String, Value>) -> Option<i64> {
    if let Some(timestamp) = object.get("timestamp").and_then(timestamp_ms) {
        return Some(timestamp);
    }
    if let Some(timestamp) = object.get("ts").and_then(timestamp_ms) {
        return Some(timestamp);
    }
    object
        .get("message")
        .and_then(Value::as_object)
        .and_then(|message| message.get("timestamp"))
        .and_then(timestamp_ms)
}

fn timestamp_ms(value: &Value) -> Option<i64> {
    match value {
        Value::String(text) => parse_iso_utc_ms(text),
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_u64().and_then(|value| i64::try_from(value).ok())),
        _ => None,
    }
}

/// Parse `YYYY-MM-DDTHH:MM:SS(.fractional)?Z` into Unix milliseconds.
fn parse_iso_utc_ms(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20 || bytes[4] != b'-' || bytes[7] != b'-' || bytes[10] != b'T' {
        return None;
    }
    if bytes[13] != b':' || bytes[16] != b':' {
        return None;
    }
    let digits = |start: usize, end: usize| -> Option<i64> {
        let slice = bytes.get(start..end)?;
        if !slice.iter().all(u8::is_ascii_digit) {
            return None;
        }
        std::str::from_utf8(slice).ok()?.parse::<i64>().ok()
    };
    let year = digits(0, 4)?;
    let month = digits(5, 7)?;
    let day = digits(8, 10)?;
    let hour = digits(11, 13)?;
    let minute = digits(14, 16)?;
    let second = digits(17, 19)?;
    if !(1..=12).contains(&month) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let max_day = days_in_month(year, month);
    if day < 1 || day > i64::from(max_day) {
        return None;
    }
    let mut index = 19;
    let mut millis = 0_i64;
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        let start = index;
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
        }
        if index == start {
            return None;
        }
        let fraction = &text[start..index];
        let mut padded = fraction.chars().take(3).collect::<String>();
        while padded.len() < 3 {
            padded.push('0');
        }
        millis = padded.parse::<i64>().ok()?;
    }
    if index != bytes.len() - 1 || bytes[index] != b'Z' {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second;
    seconds.checked_mul(1000)?.checked_add(millis)
}

fn days_in_month(year: i64, month: i64) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        _ => 0,
    }
}

/// Days since 1970-01-01 for a proleptic Gregorian date (Howard Hinnant's `days_from_civil`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// A markdown table with the header and one row per file.
pub fn render_table(rows: &[MetricsRow]) -> String {
    let mut lines = vec![table_header().to_string(), table_separator().to_string()];
    for row in rows {
        lines.push(table_row(row));
    }
    lines.join("\n")
}

/// One row plus its raw container path and identity for a subagent's orientation.
pub fn render_row(row: &MetricsRow) -> String {
    format!(
        "{}\nRaw file: `{}` (archive `{}`, file `{}`, sha256 `{}`, {} bytes)",
        table_row(row),
        row.container_path,
        row.archive,
        row.file,
        row.sha256,
        row.bytes
    )
}

fn table_header() -> String {
    "| File | Turns | Input | Output | Cache R/W | Reasoning | Total | Cost | Active | Elapsed | Tools | Errors |".to_string()
}

fn table_separator() -> String {
    "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |"
        .to_string()
}

fn table_row(row: &MetricsRow) -> String {
    let tools = if row.tool_counts.is_empty() {
        row.tool_calls.to_string()
    } else {
        let breakdown = row
            .tool_counts
            .iter()
            .map(|(name, count)| format!("{name} {count}"))
            .collect::<Vec<_>>()
            .join(", ");
        format!("{} ({breakdown})", row.tool_calls)
    };
    format!(
        "| {} | {} | {} | {} | {}/{} | {} | {} | {:.4} | {} | {} | {} | {} |",
        escape_cell(&format!("{}/{}", row.archive, row.file)),
        row.turns,
        row.input_tokens,
        row.output_tokens,
        row.cache_read_tokens,
        row.cache_write_tokens,
        row.reasoning_tokens,
        row.total_tokens,
        row.cost_usd,
        duration(row.active_ms),
        duration(row.elapsed_ms),
        escape_cell(&tools),
        row.errors,
    )
}

fn escape_cell(text: &str) -> String {
    text.replace('|', "\\|").replace('\n', " ")
}

fn duration(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms}ms")
    } else {
        format!("{:.1}s", ms as f64 / 1000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> ArchiveFile {
        ArchiveFile {
            archive: "20260101T000000Z-0123456789abcdef".to_string(),
            file: "session.jsonl".to_string(),
            sha256: "abc123".to_string(),
            host_path: std::path::PathBuf::from("/tmp/does-not-matter"),
            container_path:
                "/archive/holosmith/20260101T000000Z-0123456789abcdef/transcript/session.jsonl"
                    .to_string(),
            bytes: 100,
        }
    }

    fn line(value: serde_json::Value) -> String {
        format!("{value}\n")
    }

    #[test]
    fn metrics_sum_tokens_cost_durations_tools_and_errors_stay_in_pi_v3_shapes() {
        let mut text = String::new();
        text.push_str(&line(serde_json::json!({
            "type": "session",
            "version": 3,
            "timestamp": "2026-01-02T03:04:05.500Z"
        })));
        text.push_str(&line(serde_json::json!({
            "type": "model_change",
            "timestamp": "2026-01-02T03:04:06Z"
        })));
        text.push_str(&line(serde_json::json!({
            "type": "message",
            "timestamp": "2026-01-02T03:04:07Z",
            "message": {
                "role": "assistant",
                "content": [
                    {"type": "thinking", "thinking": "hmm"},
                    {"type": "text", "text": "let me look"},
                    {"type": "toolCall", "id": "t1", "name": "read"},
                    {"type": "toolCall", "id": "t2", "name": "read"},
                    {"type": "toolCall", "id": "t3", "name": "bash"}
                ],
                "usage": {
                    "input": 100,
                    "output": 20,
                    "cacheRead": 300,
                    "cacheWrite": 10,
                    "reasoning": 5,
                    "totalTokens": 430,
                    "cost": {"input": 0.001, "output": 0.002, "cacheRead": 0.0005, "cacheWrite": 0.0001, "total": 0.0036}
                },
                "stopReason": "toolUse",
                "durationMs": 1250
            }
        })));
        text.push_str(&line(serde_json::json!({
            "type": "message",
            "timestamp": "2026-01-02T03:04:08Z",
            "message": {
                "role": "toolResult",
                "toolCallId": "t1",
                "isError": true,
                "durationMs": 250
            }
        })));
        text.push_str(&line(serde_json::json!({
            "type": "message",
            "timestamp": "2026-01-02T03:04:09Z",
            "message": {
                "role": "assistant",
                "content": [{"type": "text", "text": "failed"}],
                "usage": {
                    "input": 5,
                    "output": 6,
                    "cacheRead": 7,
                    "cacheWrite": 8,
                    "reasoning": 2,
                    "cost": {"input": 0.1, "output": 0.2, "cacheRead": 0.3, "cacheWrite": 0.4}
                },
                "stopReason": "error",
                "durationMs": 100
            }
        })));
        // Unknown kinds, blank lines, malformed and a truncated final line are not fatal.
        text.push_str(&line(serde_json::json!({"type": "unknown_kind"})));
        text.push('\n');
        text.push_str("not json\n");
        text.push_str("{\"type\":\"message\",\"message\":");
        let row = metrics_for(&file(), text.as_bytes());
        assert_eq!(row.turns, 2);
        assert_eq!(row.input_tokens, 105);
        assert_eq!(row.output_tokens, 26);
        assert_eq!(row.cache_read_tokens, 307);
        assert_eq!(row.cache_write_tokens, 18);
        assert_eq!(row.reasoning_tokens, 7);
        // First message has explicit totalTokens 430; second has no totalTokens so 5+6+7+8 = 26.
        assert_eq!(row.total_tokens, 456);
        assert!(
            (row.cost_usd - 0.0036 - 1.0).abs() < 1e-9,
            "cost {}",
            row.cost_usd
        );
        assert_eq!(row.active_ms, 1250 + 250 + 100);
        // 2026-01-02T03:04:05.500Z to 2026-01-02T03:04:09Z = 3.5s
        assert_eq!(row.elapsed_ms, 3500);
        assert_eq!(row.tool_calls, 3);
        assert_eq!(
            row.tool_counts,
            BTreeMap::from([("bash".to_string(), 1), ("read".to_string(), 2)])
        );
        assert_eq!(row.errors, 2);
        assert_eq!(row.malformed_lines, 2);
        assert_eq!(row.bytes, 100);
        assert_eq!(row.sha256, "abc123");
        assert_eq!(row.container_path, file().container_path);
    }

    #[test]
    fn an_empty_or_nearly_empty_file_is_zeroes_with_no_elapsed_time() {
        let empty = metrics_for(&file(), b"");
        assert_eq!(empty.turns, 0);
        assert_eq!(empty.total_tokens, 0);
        assert_eq!(empty.elapsed_ms, 0);
        let one = metrics_for(
            &file(),
            b"{\"type\":\"session\",\"timestamp\":\"2026-01-02T03:04:05Z\"}\n",
        );
        assert_eq!(one.elapsed_ms, 0);
        assert_eq!(one.malformed_lines, 0);
    }

    #[test]
    fn timestamp_parses_fractional_and_rejects_invalid_and_falls_back_to_message_epoch_ms() {
        assert_eq!(parse_iso_utc_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso_utc_ms("1970-01-01T00:00:00.1Z"), Some(100));
        assert_eq!(parse_iso_utc_ms("1970-01-01T00:00:00.123456Z"), Some(123));
        assert_eq!(
            parse_iso_utc_ms("2024-02-29T00:00:00Z"),
            Some(1_709_164_800_000)
        );
        assert_eq!(parse_iso_utc_ms("2023-02-29T00:00:00Z"), None);
        assert_eq!(parse_iso_utc_ms("2026-01-01T00:00:00+00:00"), None);
        let text = concat!(
            "{\"type\":\"message\",\"message\":{\"role\":\"assistant\",\"timestamp\":1000}}\n",
            "{\"type\":\"message\",\"message\":{\"role\":\"assistant\",\"timestamp\":2500}}\n"
        );
        let row = metrics_for(&file(), text.as_bytes());
        assert_eq!(row.elapsed_ms, 1500);
    }

    #[test]
    fn negative_or_missing_durations_are_ignored_and_elapsed_is_clamped() {
        let text = concat!(
            "{\"type\":\"message\",\"timestamp\":\"2026-01-01T00:00:02Z\",\"message\":{\"role\":\"assistant\",\"durationMs\":-5}}\n",
            "{\"type\":\"message\",\"timestamp\":\"2026-01-01T00:00:01Z\",\"message\":{\"role\":\"toolResult\",\"isError\":false}}\n"
        );
        let row = metrics_for(&file(), text.as_bytes());
        assert_eq!(row.active_ms, 0);
        assert_eq!(row.elapsed_ms, 1000);
        assert_eq!(row.errors, 0);
    }

    #[test]
    fn flattened_worker_transcript_metrics_match_its_records() {
        let body = include_str!("../../tests/fixtures/retrospect/worker-transcript.jsonl");
        let row = metrics_for(&file(), body.as_bytes());
        assert_eq!(row.turns, 2);
        assert_eq!(row.input_tokens, 200);
        assert_eq!(row.output_tokens, 70);
        assert_eq!(row.cache_read_tokens, 780);
        assert_eq!(row.cache_write_tokens, 20);
        assert_eq!(row.reasoning_tokens, 20);
        assert_eq!(row.total_tokens, 1070);
        assert!(
            (row.cost_usd - 0.0079).abs() < 1e-9,
            "cost {}",
            row.cost_usd
        );
        assert_eq!(row.active_ms, 1750);
        assert_eq!(row.elapsed_ms, 1500);
        assert_eq!(row.tool_calls, 1);
        assert_eq!(row.tool_counts, BTreeMap::from([("read".to_string(), 1)]));
        assert_eq!(row.errors, 0);
        assert_eq!(row.malformed_lines, 0);
    }

    #[test]
    fn flattened_reviewer_transcript_metrics_match_its_records() {
        let body = include_str!("../../tests/fixtures/retrospect/reviewer-transcript.jsonl");
        let row = metrics_for(&file(), body.as_bytes());
        assert_eq!(row.turns, 2);
        assert_eq!(row.input_tokens, 250);
        assert_eq!(row.output_tokens, 70);
        assert_eq!(row.cache_read_tokens, 1070);
        assert_eq!(row.cache_write_tokens, 10);
        assert_eq!(row.reasoning_tokens, 19);
        assert_eq!(row.total_tokens, 1400);
        assert!(
            (row.cost_usd - 0.0105).abs() < 1e-9,
            "cost {}",
            row.cost_usd
        );
        assert_eq!(row.active_ms, 2250);
        assert_eq!(row.elapsed_ms, 2000);
        assert_eq!(row.tool_calls, 2);
        assert_eq!(
            row.tool_counts,
            BTreeMap::from([("bash".to_string(), 1), ("read".to_string(), 1)])
        );
        assert_eq!(row.errors, 2);
        assert_eq!(row.malformed_lines, 0);
    }

    #[test]
    fn a_pi_v3_tool_result_usage_counts_toward_the_parent_row() {
        let body = include_str!("../../tests/fixtures/retrospect/parent-with-subagent.jsonl");
        let row = metrics_for(&file(), body.as_bytes());
        assert_eq!(row.turns, 1);
        assert_eq!(row.input_tokens, 600);
        assert_eq!(row.output_tokens, 140);
        assert_eq!(row.cache_read_tokens, 1050);
        assert_eq!(row.cache_write_tokens, 30);
        assert_eq!(row.reasoning_tokens, 5);
        assert_eq!(row.total_tokens, 1820);
        assert!((row.cost_usd - 0.013).abs() < 1e-9, "cost {}", row.cost_usd);
        assert_eq!(row.active_ms, 600);
        assert_eq!(row.elapsed_ms, 2000);
        assert_eq!(row.tool_calls, 1);
        assert_eq!(
            row.tool_counts,
            BTreeMap::from([("subagent".to_string(), 1)])
        );
        assert_eq!(row.errors, 0);
    }

    #[test]
    fn a_flattened_envelope_accepts_top_level_fields_and_counts_tools_and_errors_once() {
        let text = concat!(
            "{\"recordType\":\"message\",\"timestamp\":\"2026-01-02T03:04:07Z\",\"role\":\"assistant\",\"content\":[{\"type\":\"toolCall\",\"id\":\"t1\",\"name\":\"bash\"}],\"usage\":{\"input\":10,\"output\":5,\"reasoning\":2,\"cost\":{\"input\":0.1,\"output\":0.2,\"cacheRead\":0.3,\"cacheWrite\":0.4}},\"stopReason\":\"error\",\"durationMs\":75}\n",
            "{\"recordType\":\"tool_start\",\"timestamp\":\"2026-01-02T03:04:07.100Z\",\"toolCallId\":\"t1\",\"toolName\":\"bash\"}\n",
            "{\"recordType\":\"tool_end\",\"timestamp\":\"2026-01-02T03:04:07.350Z\",\"toolCallId\":\"t1\",\"toolName\":\"bash\",\"isError\":true}\n",
            "{\"recordType\":\"message\",\"timestamp\":\"2026-01-02T03:04:07.400Z\",\"role\":\"toolResult\",\"toolCallId\":\"t1\",\"toolName\":\"bash\",\"isError\":true}\n"
        );
        let row = metrics_for(&file(), text.as_bytes());
        assert_eq!(row.turns, 1);
        assert_eq!(row.input_tokens, 10);
        assert_eq!(row.output_tokens, 5);
        assert_eq!(row.reasoning_tokens, 2);
        assert_eq!(row.total_tokens, 15);
        assert!((row.cost_usd - 1.0).abs() < 1e-9, "cost {}", row.cost_usd);
        assert_eq!(row.active_ms, 325);
        assert_eq!(row.elapsed_ms, 400);
        assert_eq!(row.tool_calls, 1);
        assert_eq!(row.tool_counts, BTreeMap::from([("bash".to_string(), 1)]));
        assert_eq!(row.errors, 2);
    }

    #[test]
    fn the_table_and_row_render_the_fixed_columns_and_raw_file_identity() {
        let row = MetricsRow {
            archive: "20260101T000000Z-0123456789abcdef".to_string(),
            file: "session.jsonl".to_string(),
            sha256: "abc123".to_string(),
            container_path: "/archive/holosmith/a/transcript/session.jsonl".to_string(),
            bytes: 42,
            turns: 3,
            input_tokens: 10,
            output_tokens: 20,
            cache_read_tokens: 30,
            cache_write_tokens: 40,
            reasoning_tokens: 5,
            total_tokens: 100,
            cost_usd: 0.0123,
            active_ms: 1500,
            elapsed_ms: 65000,
            tool_calls: 2,
            tool_counts: BTreeMap::from([("read".to_string(), 2)]),
            errors: 1,
            malformed_lines: 0,
        };
        let table = render_table(std::slice::from_ref(&row));
        assert!(table.starts_with("| File | Turns |"), "{table}");
        assert!(table.contains("| 20260101T000000Z-0123456789abcdef/session.jsonl | 3 | 10 | 20 | 30/40 | 5 | 100 | 0.0123 | 1.5s | 65.0s | 2 (read 2) | 1 |"), "{table}");
        let rendered = render_row(&row);
        assert!(rendered.contains(&row.container_path), "{rendered}");
        assert!(rendered.contains("abc123"), "{rendered}");
        assert!(rendered.contains("42 bytes"), "{rendered}");
        assert!(rendered.contains("| 3 | 10 | 20 |"), "{rendered}");
        assert_eq!(render_table(&[]).lines().count(), 2);
    }
}
