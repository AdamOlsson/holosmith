# A retrospective reads archived session files once and carries findings forward

The delete flow already keeps a corpus: each project's **Session record** under `<data>/archive/<project>/` holds
`session.log` and pi's own session files, ten per project (ADR-0182). ADR-0182 ended by saying reading that corpus was
somebody else's change. A **Retrospective** is that reading: an operator-triggered analysis of Holosmith's archived
session files that proposes changes to Holosmith itself to reduce token usage and wall-clock time for future
implementations.

This record decides what a Retrospective reads, how one runs, how repeat runs relate, what it produces, and how the
operator starts it and sees it.

## D1 — Scope and inputs

**Only deleted sessions of the `holosmith` project.** The corpus is every archived session file — every `*.jsonl`
under `<data>/archive/holosmith/*/transcript/`, parent and subagent child files alike. `session.log` is not read; live
session files are not read; other projects' archives are not read. The archive's own ten-per-project retention is the
corpus bound.

**The Holosmith repository is mounted read-only at `/holosmith`.** It exists so a proposed change can name a real
file and be checked against the current tree, not so the Retrospective can edit it. A trigger fails with a sentence
when the Holosmith checkout or the archive is absent, or when the provider key the fixed model needs is missing.

**The deterministic pass is numbers only, never compaction.** Before the agent starts, the controller parses every
selected session file and produces one metrics row per file: tokens (input, output, cache read/write, reasoning, total),
cost, active time from assistant and tool durations, elapsed time, turns, tool counts and errors. No session file text is
rewritten, shortened, or summarized. The full table goes to the parent agent and the report appendix; each subagent
receives its own row for orientation and the raw path of the file it analyzes.

**One subagent per archived session file, reading it whole.** The parent agent dispatches one subagent per session
file. Each subagent reads the file completely, in sequential chunks when it does not fit one read, and returns key
points with evidence. A partial read is reported as partial, never as complete. The parent synthesizes recurring
Holosmith-owned causes from the subagent results, does not substitute its own reading for a missing subagent, and
uses the fixed task template in its prompt for them.

**The model is fixed.** `opencode-go` / `deepseek-v4.1-flash` / thinking `high` are constants of the Retrospective,
not config keys, and no other model is selected from the app.

## D2 — The run is a one-shot container and a local report

**Container shape.** The Retrospective runs in the **base image**, as a one-shot `pi -p` process — no session row, no
worktree, no git branch, no Docker socket. The archive, `/holosmith` and the current Retrospective reports are mounted
read-only; a per-run `/out` directory is the only writable path. The container is on its own network and is attached
to **`key-proxy` only** — no egress proxy, no MCP/Linear proxy, no pinned-source proxy.

**Ownership across the seam.** The controller owns the trigger, the parser, the coverage ledger and report
files; the broker owns the Docker launch. The controller talks only to the broker (ADR-0194).

**Report and retention.** On success the agent's `/out/report.md` is written atomically to
`<data>/retrospect/<stamp>.md`, using the same fixed-width UTC stamp format as the archive. The directory keeps ten
reports; an eleventh write moves the oldest to `<data>/retrospect/archive/`. Archived reports stay on disk as history
but are not shown on the Retrospective screen and are not read for recurrence.

**No durability across a controller restart.** A Retrospective is best-effort: a restart or update clears run state
and boot removes any leftover Retrospective container and staging directory; no report is committed and no coverage is
recorded. The operator triggers it again. A failed run likewise commits neither report nor coverage; immediate
trigger errors are answered to the page, and a runtime failure is one in-memory sentence on the Retrospective screen
until the next run or restart.

## D3 — Coverage is incremental and all-or-nothing

An archived session file already analyzed completely is **not analyzed again** in a later Retrospective. The controller keeps an
internal coverage ledger at `<data>/retrospect/coverage.json`, keyed by the archived session file's archive directory,
filename and content hash, recording `complete`, `partial` or `failed` and the report that covered it. Entries whose
archive file is gone are pruned. Only `complete` skips a file; `failed` and `partial` are retried on the next run, with
`partial` capped at two attempts in total before it is recorded as `partial` and surfaced in Coverage rather than
retried forever.

The parent writes an internal `/out/coverage.json` sidecar beside the report. The controller consumes it to update the
ledger and deletes it; the product artifact remains the markdown report only. Coverage is committed **all-or-nothing**
with the report: a run that fails part-way marks no file complete and the same files are selected next time.

When there are no new or unfinished files to analyze, the trigger does no work and writes no report; the
Retrospective screen says there is nothing new. A prompt or model change does not by itself invalidate old coverage;
re-analyzing everything would be an explicit future action with its own decision.

## D4 — Recurrence is carried across the last ten reports

The parent reads the current reports (the last ten, read-only) before synthesizing. Each finding is labelled `new` or
`continuing`, names the earlier report and finding it continues when applicable, and counts a Retrospective only for a
run whose new session files show the pattern again. An earlier finding absent from the new files is listed under *Not
observed in new logs* — not called resolved — and an earlier finding is never re-reported as new. The latest report
opens with a *Recurring across retrospectives* section. Lineage ends at the ten visible reports; archived reports are
outside recurrence matching. Every archived session file remains analyzed once by default, so a recurrence count
grows only from new evidence.

## D5 — The screen and the trigger

**The app bar menu returns.** The retired gear/menu (ADR-0160, ADR-0161) is restored with a **Retrospective** item;
pressing it opens the Retrospective screen at `/retrospective`. The screen has the Run button at the top — a single
tap, no confirmation — and the history of the last ten reports below it. A report opens at its own address,
`/retrospective/<stamp>`, with back returning to the list. History entries show the local date/time and title.

**Report rendering is local and dependency-free.** The app renders reports with a minimal safe markdown renderer for
headings, lists, bold, inline code, code blocks and links, escaping HTML, tested in `web/test/`; no npm dependency is
added. Acting on a finding is copying its ticket-ready block — no server-side Linear write, no session creation, no
automatic prompt.

**Running text.** While a Retrospective is running the app bar shows the inert text `retrospective running...`
immediately after the version; nothing is shown otherwise. It appears on the screens that draw the app bar, not the
session screen (ADR-0153). The page polls the status only while a run is active.

## What this is not

- **Not a compaction or summary pipeline.** Raw archived session files are the subagents' input; the deterministic pass
  produces metrics only.
- **Not an automatic implementer.** The repository is read-only, the report is local, and no Linear issue, branch or
  session is written.
- **Not a cross-project analysis.** Only the `holosmith` project's archive is read, and findings must be
  Holosmith-owned.
- **Not a recovery path or a database feature.** No schema change and no table; the report, coverage ledger and
  run staging live under `<data>/retrospect/`.
- **Not a change to archive retention.** Archived reports are history outside the ten current reports; this record
  does not change the archive's retention or the delete flow.
