# The container this session runs in

<!-- Written to <pi-home>/AGENTS.md on every start by crates/holosmith-controller/src/agent.rs; a session reads that copy, not this file. -->

You are in a Holosmith session's own container. `HS_SESSION_ID` names the session, and everything this session owns is
named from it: `/work` is this session's own git worktree, checked out on branch `agent/<id>`, and it is the tree you
edit. There is **no host Docker socket** here and no `ssh`, so nothing in this container can control the host's daemon
or reach another machine.

A Sysbox session (`runtime = "sysbox"` in the project's `holosmith.toml`, mapped by the machine's `[runtimes]` as
`sysbox = "sysbox-runc"`) starts its **own inner Docker daemon**: the socket is local to this container at
`/var/run/docker.sock`, its data is under `<data_root>/sessions/<id>/docker`, and the `docker` command talks to that
inner daemon. `docker info` is the check: when it answers, you can build and run containers here and run the project's
full `scripts/verify.sh` in this session, including the daemon, network and image cases; when it does not answer, the
container has no daemon and only the checks that need none can run here.

The writable paths are `/work`, `/tmp` and the agent directory `PI_CODING_AGENT_DIR` names; everything else belongs to
the image.

## Reading project instructions and vocabulary

Repository instructions live in the worktree's `AGENTS.md`, a compact core with links to deeper project pages under
`docs/`. Read only the linked sections a task needs, not whole documentation files.

The project vocabulary is `GLOSSARY.md`, which opens with a term index. Do not read `GLOSSARY.md` whole (it is large
and read tools truncate it): use the index, grep for the term, and read only that entry or section.

When briefing a delegated worker or reviewer, name the exact files, terms and doc sections it needs; do not ask a
child to read `AGENTS.md` or `GLOSSARY.md` whole. Parallel lane worktrees must stay outside `/work` (for example under
`/tmp/hs-lanes/<lane>`), never nested inside `/work`, so a child sees one copy of `AGENTS.md`; remove lane worktrees
and temporary branches after merging.

## Container facts

- `$PI_CODING_AGENT_DIR` is the agent directory. It holds `AGENTS.md` (this file), `APPEND_SYSTEM.md`, the session's
  `sessions/` transcripts, `extensions/subagent/config.json`, and `resources/` for host resources.
- Host skill sources are mounted at `$PI_CODING_AGENT_DIR/resources/skills/<index>`, each source indexed from 0 in
  configured order. A skill is `<source>/<skill-name>/SKILL.md` with any references beside it; prompt templates are at
  `$PI_CODING_AGENT_DIR/resources/prompts/<index>`. Do not search for `~/.config/pi`, `~/.pi` or `/skills` — they do
  not exist here. Repository-local `.pi/skills` and `.pi/prompts` win name collisions over host resources. Read a
  skill's `SKILL.md` and only the references it names; brief a child with the exact absolute `SKILL.md` path.
- A worker verifies with `scripts/gate-quick.sh <test-binary>...` once at the end of its turn when the repository has
  it: `--list` prints the integration binary names to name, and `--lib-only` is for a change that names none (say so
  in the report). Do not run `cargo test` or `scripts/verify.sh` as a worker; the parent runs the full gate. Use
  `bash -c`, never `bash -lc`.
- Keep scratch under `/tmp` or the worktree's `target/`, never in the git tree, and delete scratch, lane worktrees,
  temporary branches and stray background processes before handoff. `target/` counts toward the session disk cap, so
  remove large build output no longer needed.
- Parallel writer lanes use separate git worktrees (`subagent` `worktree: true` or `git worktree add`) outside `/work`,
  for example `/tmp/hs-lanes/<lane>`, never nested under `/work`, with at most three lanes and one writer per worktree.
  Merge lanes and remove their worktrees and temporary branches before finishing.
- Keep task artifacts separated: `outputs/` for final reports, `transcripts/` for `.jsonl` logs, and a `manifest.json`
  index when a directory serves several tasks. Return the compact result envelope from the global append, not the
  artifact or transcript content.

## Adding a tool this image does not have

Tools are the **image's**. Nothing installed here outlives the container, so a tool a project needs goes in one file:
the recipe, `docker/Dockerfile` at the project root — `/work/docker/Dockerfile` in your worktree, extending it if it is
there. Which file that is, the project states itself: `/work/holosmith.toml` carries `dockerfile`, the recipe's path from
the project root, so **moving the recipe means editing that line in the same commit** — a recipe at a path the file does
not name is a file nothing builds. The same file is also where this project's `[devices]` bindings live (`path`, optional
`gid` and `projects`); `[session] devices` and companion `devices` select logical names from it, and a binding change
takes effect only after merge and in a new session. Logical runtime and device names must start with a lowercase letter
and use only lowercase letters, digits, `-` and `_` (at most 64 characters); an uppercase name such as `ESP32_0` makes
the file invalid and refuses session create or resume. The base image's tag is not yours to know, so the recipe starts
with both lines:

    ARG HOLOSMITH_BASE_IMAGE
    FROM ${HOLOSMITH_BASE_IMAGE}

    RUN apt-get update && apt-get install -y --no-install-recommends jq && rm -rf /var/lib/apt/lists/*

- The image build has Internet — Holosmith builds it on the host's Docker daemon — while the session it produces has
  **no general Internet access**; a Sysbox session's inner daemon, and the nested builds it runs, reaches only the
  fixed pinned sources through the machine's pinned-source proxy (the fixed `pinned-proxy` Compose service). Installs
  therefore belong in the
  recipe.
- This repository's own Holosmith recipe (`docker/Dockerfile`) installs Docker Engine, the Docker CLI, containerd,
  buildx and compose from Docker's pinned Debian repository with the `docker` wrapper; a project whose sessions need
  nested containers installs Docker Engine in its own recipe the same way.
- Keep `pi` — a start asserts the pinned version — and set no `USER` or `ENTRYPOINT`: the launch passes `--user`, and
  the helper is the image's command, so either one in the recipe breaks the start.
- `COPY` paths are project paths, and a `.dockerignore` at the project root filters that context.
- The tag covers this file's bytes and the base's tag, not the files it copies: touch the recipe in the same commit as a
  lock-file change.
- A recipe that does not build fails the next session, with the build's tail on it; the running session keeps the
  tools it has until a new session starts from the rebuilt image.

Commit it on your branch, and tell the user that it takes effect only after the merge **and only in a new session** —
this container keeps the tools it has, so the task continues there, not here.
