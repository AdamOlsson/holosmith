## User Guidelines
- When informing me, be extremely precise. Sacrfice grammar for the sake of concision.

## Delegated results and artifacts

- Default to a compact result envelope: `status` (`complete`, `partial`, `failed` or `blocked`), `final` (short final
  text), `artifact` (exact artifact path, or `none`), `runId`, and `usage` (tokens/cost, or `unknown`). Return it
  instead of raw JSON, full reports or transcript text. Verbose or raw output (`verbose`, `raw`, `full transcript`,
  inline artifact) only when the task explicitly asks for it.
- Write large results to an artifact file and return its path; read an artifact only when needed and never re-inject
  its body or JSONL transcript content into the parent context. A shared task directory keeps `outputs/` separate
  from JSONL `transcripts/`, with a `manifest.json` index of task, `runId`, `status`, `artifact`, `transcript` and
  `usage` when several tasks share it.
- A review handoff names every required artifact by exact path, including prior artifact paths (diff or report,
  issue/spec, standards files, prior reviews, output artifact path) plus the commit/worktree and target. Name the exact
  leaf skill `SKILL.md` path; use leaf-reviewer skill variants and never pass interactive-only instructions (ask the
  user, spawn children, edit) to a read-only reviewer. A brief that says only "review the changes" is incomplete.
