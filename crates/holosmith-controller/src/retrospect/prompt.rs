//! Render the Retrospective prompt from the embedded `prompts/retrospective.md` template.
//!
//! One file holds the parent template and the fixed subagent template, separated by markers. Rendering
//! substitutes the shared paths/model constants and this run's selected files, metrics table, prior reports and
//! capped partial entries, and rejects any unresolved placeholder.

use std::fmt;

use holosmith_core::retrospect as shared;

use super::ledger::CappedPartial;
use super::parser::{self, MetricsRow};
use super::reports::ReportSummary;
use super::scan::ArchiveFile;

/// The repository's prompt file, embedded in the controller binary.
pub const SOURCE: &str = include_str!("../../../../prompts/retrospective.md");

pub const PARENT_MARKER: &str = "<!-- parent -->";
pub const SUBAGENT_MARKER: &str = "<!-- subagent-template -->";

/// Everything one prompt rendering needs.
pub struct PromptContext<'a> {
    pub files: &'a [ArchiveFile],
    pub rows: &'a [MetricsRow],
    pub table: String,
    pub current_reports: &'a [ReportSummary],
    pub capped_partial: &'a [CappedPartial],
}

/// The rendered parent prompt and its embedded subagent task template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedPrompt {
    pub parent: String,
    pub subagent_template: String,
}

/// Why the prompt could not be rendered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptError {
    MissingMarker(&'static str),
    Unresolved(String),
}

impl fmt::Display for PromptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingMarker(marker) => {
                write!(
                    f,
                    "the retrospective prompt is missing the `{marker}` marker"
                )
            }
            Self::Unresolved(placeholder) => {
                write!(
                    f,
                    "the retrospective prompt has an unresolved placeholder `{placeholder}`"
                )
            }
        }
    }
}

impl std::error::Error for PromptError {}

/// Render both sections for one run.
pub fn render(ctx: &PromptContext<'_>) -> Result<RenderedPrompt, PromptError> {
    let (parent_raw, template_raw) = split_sections(SOURCE)?;
    let shared_pairs = shared_pairs();
    let template = substitute(template_raw, &shared_pairs)?;
    let selected_files = render_selected_files(ctx.files, ctx.rows);
    let prior_reports = render_prior_reports(ctx.current_reports);
    let capped_partial = render_capped_partial(ctx.capped_partial);
    let mut parent_pairs = shared_pairs;
    parent_pairs.extend([
        ("{{selected_count}}", ctx.files.len().to_string()),
        ("{{selected_files}}", selected_files),
        ("{{metrics_table}}", ctx.table.trim().to_string()),
        ("{{prior_reports}}", prior_reports),
        ("{{capped_partial}}", capped_partial),
        ("{{subagent_template}}", template.clone()),
    ]);
    let parent = substitute(parent_raw, &parent_pairs)?;
    Ok(RenderedPrompt {
        parent,
        subagent_template: template,
    })
}

fn split_sections(source: &str) -> Result<(&str, &str), PromptError> {
    let parent_at = source
        .find(PARENT_MARKER)
        .ok_or(PromptError::MissingMarker(PARENT_MARKER))?;
    let subagent_at = source
        .find(SUBAGENT_MARKER)
        .ok_or(PromptError::MissingMarker(SUBAGENT_MARKER))?;
    if subagent_at < parent_at {
        return Err(PromptError::MissingMarker(SUBAGENT_MARKER));
    }
    let parent = source[parent_at + PARENT_MARKER.len()..subagent_at].trim();
    let template = source[subagent_at + SUBAGENT_MARKER.len()..].trim();
    Ok((parent, template))
}

fn shared_pairs() -> Vec<(&'static str, String)> {
    vec![
        ("{{provider}}", shared::PROVIDER.to_string()),
        ("{{model_id}}", shared::MODEL_ID.to_string()),
        ("{{model}}", shared::MODEL.to_string()),
        ("{{thinking}}", shared::THINKING.to_string()),
        ("{{repo_at}}", shared::REPO_AT.to_string()),
        ("{{archive_at}}", shared::ARCHIVE_AT.to_string()),
        ("{{reports_at}}", shared::REPORTS_AT.to_string()),
        ("{{out_at}}", shared::OUT_AT.to_string()),
        (
            "{{prompt_path}}",
            format!("{}/{}", shared::OUT_AT, shared::PROMPT_FILE),
        ),
        (
            "{{report_path}}",
            format!("{}/{}", shared::OUT_AT, shared::REPORT_FILE),
        ),
        (
            "{{coverage_path}}",
            format!("{}/{}", shared::OUT_AT, shared::COVERAGE_FILE),
        ),
    ]
}

fn substitute(raw: &str, pairs: &[(&str, String)]) -> Result<String, PromptError> {
    let mut rendered = raw.to_string();
    for (placeholder, value) in pairs {
        rendered = rendered.replace(placeholder, value);
    }
    if let Some(index) = rendered.find("{{") {
        let tail = &rendered[index..];
        let end = tail.find("}}").map_or(tail.len(), |end| end + 2);
        return Err(PromptError::Unresolved(tail[..end].to_string()));
    }
    Ok(rendered)
}

fn render_selected_files(files: &[ArchiveFile], rows: &[MetricsRow]) -> String {
    if files.is_empty() {
        return "(no selected archived session files)".to_string();
    }
    let mut lines = Vec::new();
    for file in files {
        lines.push(format!(
            "- `{}` (archive `{}`, file `{}`, sha256 `{}`, {} bytes)",
            file.container_path, file.archive, file.file, file.sha256, file.bytes
        ));
        if let Some(row) = rows.iter().find(|row| {
            row.archive == file.archive && row.file == file.file && row.sha256 == file.sha256
        }) {
            let rendered = parser::render_row(row);
            for line in rendered.lines() {
                lines.push(format!("  - {line}"));
            }
        }
    }
    lines.join("\n")
}

fn render_prior_reports(reports: &[ReportSummary]) -> String {
    if reports.is_empty() {
        return "(no prior current reports)".to_string();
    }
    reports
        .iter()
        .map(|report| format!("- `{}`: {}", report.stamp, report.title))
        .collect::<Vec<_>>()
        .join("\n")
}

fn render_capped_partial(capped: &[CappedPartial]) -> String {
    if capped.is_empty() {
        return "(none)".to_string();
    }
    capped
        .iter()
        .map(|entry| {
            format!(
                "- `{}/{}` (sha256 `{}`, attempts {})",
                entry.archive, entry.file, entry.sha256, entry.attempts
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn file() -> ArchiveFile {
        ArchiveFile {
            archive: "20260101T000000Z-0123456789abcdef".to_string(),
            file: "session.jsonl".to_string(),
            sha256: "deadbeef".to_string(),
            host_path: std::path::PathBuf::from("/tmp/session.jsonl"),
            container_path:
                "/archive/holosmith/20260101T000000Z-0123456789abcdef/transcript/session.jsonl"
                    .to_string(),
            bytes: 42,
        }
    }

    fn row(file: &ArchiveFile) -> MetricsRow {
        MetricsRow {
            archive: file.archive.clone(),
            file: file.file.clone(),
            sha256: file.sha256.clone(),
            container_path: file.container_path.clone(),
            bytes: file.bytes,
            turns: 1,
            input_tokens: 2,
            output_tokens: 3,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            total_tokens: 5,
            cost_usd: 0.01,
            active_ms: 20,
            elapsed_ms: 30,
            tool_calls: 0,
            tool_counts: BTreeMap::new(),
            errors: 0,
            malformed_lines: 0,
        }
    }

    #[test]
    fn both_sections_render_without_placeholders_and_embed_the_template() {
        let file = file();
        let row = row(&file);
        let table = parser::render_table(std::slice::from_ref(&row));
        let reports = vec![ReportSummary {
            stamp: "20260102T000000Z".to_string(),
            title: "Earlier Findings".to_string(),
        }];
        let capped = vec![CappedPartial {
            archive: file.archive.clone(),
            file: file.file.clone(),
            sha256: file.sha256.clone(),
            attempts: 2,
        }];
        let rendered = render(&PromptContext {
            files: std::slice::from_ref(&file),
            rows: std::slice::from_ref(&row),
            table: table.clone(),
            current_reports: &reports,
            capped_partial: &capped,
        })
        .expect("render");
        for text in [&rendered.parent, &rendered.subagent_template] {
            assert!(!text.contains("{{"), "unresolved placeholder: {text}");
        }
        let parent = &rendered.parent;
        assert!(parent.contains(&file.container_path), "{parent}");
        assert!(parent.contains("deadbeef"), "{parent}");
        assert!(parent.contains(&table), "{parent}");
        assert!(parent.contains("20260102T000000Z"), "{parent}");
        assert!(parent.contains("Earlier Findings"), "{parent}");
        assert!(parent.contains("attempts 2"), "{parent}");
        assert!(
            parent.contains(&rendered.subagent_template),
            "template not embedded"
        );
        for required in [
            shared::MODEL,
            shared::MODEL_ID,
            shared::THINKING,
            shared::PROVIDER,
            shared::REPO_AT,
            shared::ARCHIVE_AT,
            shared::REPORTS_AT,
            shared::OUT_AT,
            "/out/report.md",
            "/out/coverage.json",
            "complete",
            "partial",
            "failed",
            "archive",
            "file",
            "sha256",
            "status",
            "Recurring across retrospectives",
            "Not observed in new logs",
            "Coverage",
            "Appendix: metrics",
            "one subagent",
            "retrospective-reviewer",
            "read_jsonl_record",
            "ticket-ready",
            "only the files selected for this run",
            "Capped partial files appear under the report's `## Coverage` section only (not in the sidecar)",
            "rejects a sidecar that names a file not selected for this run",
        ] {
            assert!(
                parent.contains(required),
                "parent prompt lacks {required:?}"
            );
        }
        assert!(
            rendered
                .subagent_template
                .contains("Never report a partial read as `complete`")
        );
        assert!(rendered.subagent_template.contains("read_jsonl_record"));
        assert!(rendered.subagent_template.contains("50 KB"));
        assert!(rendered.subagent_template.contains(shared::OUT_AT));
    }

    #[test]
    fn an_empty_run_renders_none_markers() {
        let rendered = render(&PromptContext {
            files: &[],
            rows: &[],
            table: parser::render_table(&[]),
            current_reports: &[],
            capped_partial: &[],
        })
        .expect("render");
        assert!(
            rendered
                .parent
                .contains("(no selected archived session files)")
        );
        assert!(rendered.parent.contains("(no prior current reports)"));
        assert!(rendered.parent.contains("(none)"));
    }

    #[test]
    fn missing_markers_and_unresolved_placeholders_are_errors() {
        assert_eq!(
            split_sections("no markers here"),
            Err(PromptError::MissingMarker(PARENT_MARKER))
        );
        assert_eq!(
            split_sections("<-- parent -->\nbody\n"),
            Err(PromptError::MissingMarker(PARENT_MARKER))
        );
        assert_eq!(
            split_sections("<!-- parent -->\nbody\n"),
            Err(PromptError::MissingMarker(SUBAGENT_MARKER))
        );
        assert_eq!(
            substitute("x {{unknown}} y", &[]),
            Err(PromptError::Unresolved("{{unknown}}".to_string()))
        );
    }
}
