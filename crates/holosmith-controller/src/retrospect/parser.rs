//! Deterministic metrics for one archived pi v3 JSONL session file.
//!
//! This pass is numbers only and never rewrites, shortens or summarizes the transcript. It streams one JSON
//! object per line, ignores record kinds it does not know, counts malformed/truncated lines, and sums token,
//! cost and duration counters into one [`MetricsRow`] per file.

use std::collections::BTreeMap;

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
        if let Some(timestamp) = line_timestamp(object) {
            earliest = Some(earliest.map_or(timestamp, |held| held.min(timestamp)));
            latest = Some(latest.map_or(timestamp, |held| held.max(timestamp)));
        }
        if object.get("type").and_then(Value::as_str) != Some("message") {
            continue;
        }
        let Some(message) = object.get("message").and_then(Value::as_object) else {
            continue;
        };
        match message.get("role").and_then(Value::as_str) {
            Some("assistant") => apply_assistant(&mut row, message),
            Some("toolResult") => apply_tool_result(&mut row, message),
            _ => {}
        }
    }
    if let (Some(first), Some(last)) = (earliest, latest) {
        row.elapsed_ms = u64::try_from(last.saturating_sub(first).max(0)).unwrap_or(u64::MAX);
    }
    row
}

fn apply_assistant(row: &mut MetricsRow, message: &Map<String, Value>) {
    row.turns = row.turns.saturating_add(1);
    if let Some(duration) = nonneg_ms(message.get("durationMs")) {
        row.active_ms = row.active_ms.saturating_add(duration);
    }
    if let Some(usage) = message.get("usage").and_then(Value::as_object) {
        let input = field(usage, "input");
        let output = field(usage, "output");
        let cache_read = field(usage, "cacheRead");
        let cache_write = field(usage, "cacheWrite");
        let reasoning = field(usage, "reasoning");
        row.input_tokens = row.input_tokens.saturating_add(input);
        row.output_tokens = row.output_tokens.saturating_add(output);
        row.cache_read_tokens = row.cache_read_tokens.saturating_add(cache_read);
        row.cache_write_tokens = row.cache_write_tokens.saturating_add(cache_write);
        row.reasoning_tokens = row.reasoning_tokens.saturating_add(reasoning);
        let total = match usage.get("totalTokens").and_then(number_u64) {
            Some(total) => total,
            None => input
                .saturating_add(output)
                .saturating_add(cache_read)
                .saturating_add(cache_write),
        };
        row.total_tokens = row.total_tokens.saturating_add(total);
        let cost = usage_cost(usage);
        if cost.is_finite() {
            row.cost_usd += cost;
        }
    }
    if let Some(content) = message.get("content").and_then(Value::as_array) {
        for item in content {
            let Some(item) = item.as_object() else {
                continue;
            };
            if item.get("type").and_then(Value::as_str) != Some("toolCall") {
                continue;
            }
            row.tool_calls = row.tool_calls.saturating_add(1);
            if let Some(name) = item.get("name").and_then(Value::as_str) {
                let count = row.tool_counts.entry(name.to_string()).or_insert(0);
                *count = count.saturating_add(1);
            }
        }
    }
    if message.get("stopReason").and_then(Value::as_str) == Some("error") {
        row.errors = row.errors.saturating_add(1);
    }
}

fn apply_tool_result(row: &mut MetricsRow, message: &Map<String, Value>) {
    if let Some(duration) = nonneg_ms(message.get("durationMs")) {
        row.active_ms = row.active_ms.saturating_add(duration);
    }
    if message.get("isError").and_then(Value::as_bool) == Some(true) {
        row.errors = row.errors.saturating_add(1);
    }
}

fn usage_cost(usage: &Map<String, Value>) -> f64 {
    let Some(cost) = usage.get("cost") else {
        return 0.0;
    };
    if let Some(number) = cost.as_f64().filter(|value| value.is_finite()) {
        return number;
    }
    let Some(cost) = cost.as_object() else {
        return 0.0;
    };
    if let Some(total) = cost.get("total").and_then(Value::as_f64)
        && total.is_finite()
    {
        return total;
    }
    ["input", "output", "cacheRead", "cacheWrite"]
        .into_iter()
        .filter_map(|key| cost.get(key).and_then(Value::as_f64))
        .filter(|value| value.is_finite())
        .sum()
}

fn field(object: &Map<String, Value>, key: &str) -> u64 {
    object.get(key).and_then(number_u64).unwrap_or(0)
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
