---
name: principles
description: "Apply throughout any task, and before starting a new kind of work. Parent skill for all principle-<name> skills: tells you the naming pattern, when to invoke each principle, and to pass them to subagents."
---

# Principles

Principles are leaf skills named `principle-<name>`, each in its own directory at
`$PI_CODING_AGENT_DIR/skills/principle-<name>/SKILL.md`.

Read every applicable leaf `SKILL.md` in full before acting on it. Cite only principles you actually read this session, and name the specific choice each one changed.

## Available principles

- **`principle-subtract-before-you-add`** — sequencing an addition, refactor, or rewrite. Remove dead code, redundant validators, and stub references first, then build on the simpler base.
- **`principle-fix-root-causes`** — debugging. Trace each symptom to the first place the system went wrong and fix it there. A guard is a fix only when the state it handles is legitimate.
- **`principle-guard-the-context-window`** — context filling up: large outputs, long files, repeated reads, fan-out planning. Route bulk to subagents; keep summaries in the main thread, not raw payloads.
- **`principle-laziness-protocol`** — refactoring, sizing a diff, or tempted to add abstractions, layers, or signal threading. Bias toward deletion and the smallest change that solves the problem.
- **`principle-minimize-reader-load`** — reviewing or shaping code that is hard to trace. Count layers between question and answer and hidden state in the reader's head; collapse one-caller wrappers and shrink mutable scope.
- **`principle-redesign-from-first-principles`** — integrating a new requirement into an existing design. Redesign as if the requirement had been foundational from the start.
- **`principle-sequence-verifiable-units`** — multi-step work (sweeps, migrations, runs of similar edits) and stacking commits/PRs. Break work into small units that each end in a verifiable state, check each before the next.

## When to invoke

Check this list continuously while working, not only at the start. Whenever a situation matches an entry, read that principle's `SKILL.md` before proceeding. If a new principle is added, it will match `principle-<name>`; discover it by listing `$PI_CODING_AGENT_DIR/skills/principle-*/SKILL.md`.

## Subagents

Subagents do not inherit your loaded principles. Before spawning any subagent, include in its brief:

> Read `$PI_CODING_AGENT_DIR/skills/principles/SKILL.md` before anything else, then read and apply every applicable `principle-<name>` skill.

Include the relevant principle paths explicitly when you already know which apply. Subagents that spawn their own subagents propagate the same instruction.
