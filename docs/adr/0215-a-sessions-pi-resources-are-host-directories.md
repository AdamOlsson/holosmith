# A session's Pi resources are host directories

A session's pi resources were baked into the controller: `prompts/skills/` was embedded and copied into
`<pi-home>/skills/`, so adding a skill or a prompt template meant editing Holosmith, rebuilding the controller image
and redeploying the stack (ADR-0204). The operator's skills and prompt templates live in host repositories instead, and
editing a file there should reach the next session without rebuilding anything.

## Decisions

- The machine's config, `[agent]`, carries two arrays of host directories: `skill_dirs` and `prompt_dirs`. Both default
  to empty; paths must be clean absolute paths with no `.` or `..`, and duplicates are refused. The lists apply to every
  session of every project and are read when the controller starts. Changing a list needs `docker compose restart
  controller`; adding or editing files inside a listed directory needs neither a rebuild nor a restart.
- Each configured directory is bind-mounted into the session at its own path under the agent directory —
  `<pi-home>/resources/skills/<index>` and `<pi-home>/resources/prompts/<index>`, index preserving config order, the
  directories created by the controller — **read-write** for both kinds, so an agent can add a skill or a prompt
  template to the host tree. A Retrospective run mounts the same directories read-only.
- Pi is pointed at the mounted directories with explicit repeatable launch flags: `--skill <path>` for each skill source
  and `--prompt-template <path>` for each prompt-template source. They are not written into `settings.json`, because Pi
  loads user settings resource arrays before project-auto-discovered `.pi/` resources, while CLI resource paths are
  merged after them: the flags make a repository's own `.pi/skills` and `.pi/prompts` win name collisions, which is the
  agreed precedence. Within host sources, an earlier entry in the list wins a collision.
- The broker's session-mount whitelist accepts exactly the configured host resource paths (still refusing secrets, the
  Docker socket and anything not configured), and passes them with Docker `--mount type=bind` rather than `-v` so a
  missing source fails the session create instead of `-v` silently creating an empty root-owned directory. The
  controller and broker cannot see arbitrary host paths, so `doctor` reports configured paths as unchecked unless they
  lie under `data_root` or `projects_root`.
- Holosmith keeps two product-owned Pi texts, written to the agent directory on every start: `AGENTS.md` from
  `prompts/session.md` (the container environment facts) and `APPEND_SYSTEM.md` from `prompts/APPEND_SYSTEM.md` (the
  global system-prompt append). The embedded skill tree `prompts/skills/` is deleted; there are no built-in skills.
- The Retrospective prompt stays a product-owned embedded template, `prompts/retrospective.md`, rendered by the
  controller as before; a Retrospective run also receives the host `APPEND_SYSTEM.md` and the configured resource
  directories read-only. `prompts/orchestrate.md` and its `.pi/settings.json` registration are deleted from this
  repository; it lives in a host prompt-template source.

## Consequences

Adding or changing skills and prompt templates is a host file edit, taking effect in the next session (and after Pi's
`/reload` in a live session). A session can write to a configured host directory outside its `/work` worktree, and those
edits are not part of Holosmith's git workflow — the operator configured the directory as writable. A configured source
missing on the host fails the session create, naming the path. The container's session uid (the data root's owner) must
be able to write a writable source, or writes fail with ordinary permission errors while reads still work.

This amends ADR-0204: the global append remains built in, the skill tree is no longer built in.
