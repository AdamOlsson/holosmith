# Session facts name resources, and delegated results stay compact

Agents learned the host resource layout, the worker gate and the lane rules by exploring, reviewers received
interactive-only skill instructions, delegated results carried large inline JSON or duplicated artifact content and hid
`runId`, and shared artifact directories mixed outputs with JSONL transcripts.

## Decisions

- `prompts/session.md` gains a short **Container facts** section: the agent directory and host resource paths
  (`$PI_CODING_AGENT_DIR/resources/skills/<index>/<name>/SKILL.md` and `.../prompts/<index>`), the rule against
  searching `~/.config/pi` or `~/.pi` paths, the worker gate command (`scripts/gate-quick.sh`, `--list`,
  `--lib-only`), scratch cleanup, lane worktree bounds outside `/work`, and artifact separation (`outputs/` versus
  `transcripts/`, optional `manifest.json`).
- `prompts/APPEND_SYSTEM.md` makes the compact delegated result envelope the default — `status`, `final`, `artifact`,
  `runId`, `usage` — with verbose/raw output only on explicit request. It requires large content to be written to an
  artifact path instead of inlined and never re-injected into the parent context, and it requires review briefs to
  name every required artifact path and the exact leaf skill path/variant rather than interactive parent skills.
- `AGENTS.md` repeats the repo-facing rules for worker/reviewer briefs, artifact separation and lane worktrees.
- `agent::subagent_config` also renders pi-subagents' fixed `artifactDir: "session"`, `inlineToolDisplay: "summary"` and
  `activeRunsPrompt: true`. A Retrospective run writes that delegation config beside its global append as well.

## Consequences

A new worker can read the resource paths and gate command from its instructions instead of exploring; review briefs
name their inputs and leaf skills; large outputs and JSONL transcripts stay out of the parent context and remain
separated on disk. The compact envelope is prompt guidance because pi-subagents has no config key for envelope content;
the three fixed extension keys cover only artifact placement and result/run-id visibility.
