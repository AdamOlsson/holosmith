# The session agent gets a system append and skills

> **Amended by ADR-0215.** The built-in skill tree is gone: skills and prompt templates come from host resource
directories (`[agent] skill_dirs` / `prompt_dirs`), and the global append and environment prompt stay built in.

The host's pi installation carries user-level instructions in `<agent-dir>/APPEND_SYSTEM.md` and skill directories
under `<agent-dir>/skills/`. A session's agent had only the container facts in `<pi-home>/AGENTS.md`, so it lacked that
global append and those skills.

## Decisions

- `prompts/APPEND_SYSTEM.md` is the system-prompt append, written to `<pi-home>/APPEND_SYSTEM.md` on every start.
- `prompts/skills/` is the skill tree, embedded in the controller binary and written into `<pi-home>/skills/` on every
  start. pi discovers skills there by its agent-directory rule, without a settings entry.
- `agent::write_environment` writes `<pi-home>/AGENTS.md`, `<pi-home>/APPEND_SYSTEM.md` and the skills tree together;
  the container step calls it on every start so a release's updated text and skills reach the next session.
- The copied `principles` skill names the session's own path (`$PI_CODING_AGENT_DIR/skills`), not the host account's
  `~/.config/pi/skills`, so subagent instructions resolve inside a container.

## Consequences

Every session's `pi-home` carries the environment description, the global system append and the skill tree. Updating
the append or adding a skill is an edit under `prompts/` and a rebuild of the controller image.
