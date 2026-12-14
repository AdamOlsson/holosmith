# Architecture

Read this before trusting the machine with a repository: the roles, the state machine, and where isolation actually
comes from. [Back to README](../README.md).

```text
                    phone / browser
                          │  HTTPS (Tailscale) or plain HTTP on the LAN
                          ▼
                 ┌──────────────────┐
                 │  control listener │  API + embedded PWA
                 └────────┬─────────┘
                          │
        ┌─────────────────┴──────────────────┐
        │                                    │
   hub role                             server role
   registry +                           sessions,
   forwarding                           events, SQLite
                          │
                    provisioner ──► Docker container (pi) on an internal network
                          │              │
                    git worktree         ├─ key proxy  (provider key never enters)
                    agent/<id>           ├─ MCP proxy  (tool key never enters, joined while [linear] mcp configures one)
                                         └─ egress proxy (allow-listed HTTPS)
```

**One binary, three roles.** Holosmith is one static binary, and the same binary is a server (runs sessions), a hub
(forwards to several servers, so one page drives several machines), or both. SQLite is bundled and the web app is
built in. `serve` reads `role` from the config: `hub`, `server`, or `both`. A hub has no Docker and no sessions; it
serves the app, the host registry, and forwards the session API. A server runs sessions and owns the session API.
Every role answers the same paths.

**Sessions are a state machine.** A create answers `202` and the provisioner walks `starting → idle` (or `error`),
creating the network, worktree, container and agent. Resume, delete, idle-stop, drain, disk cap and expiry all apply
transitions through one table. Crash recovery reconciles rows and containers on boot. The session screen is the
agent's **terminal** — you type into it, and its bytes are the agent's output — beside the changes view (the diff of
`agent/<id>` against the base) and the merge into one of `merge.targets` — `main` and `master` by default.

**A session's record is two durable things, and neither is the other's.** The agent's output is the terminal's byte
stream, recorded per session (`terminal_chunks`) and replayed into a pane; the event log is the machine's news — a
`session.status` per transition and an `error` per policy — written by one writer that batches into SQLite (`WAL`,
`synchronous=FULL`) and broadcasts after commit, and read by clients as a replayable SSE stream (ADR-0140, ADR-0147).

**Work happens on the host.** Each session has a git worktree and an `agent/<id>` branch. The server reads changes,
computes diffs, merges into a target branch, and optionally pushes; the container only edits files. The `.git` mount
is hardened read-only for hooks and config. Merges and pushes run on the host as you, with your own git credentials,
so a project must be one you can push from.

**Isolation is topology.** A session gets an `--internal` network. The only routes out are the key proxy (provider
calls, with a per-session dummy key — always joined, because a model call works either way), the MCP proxy (a tool's
stored key, for the hosts `key::TOOLS` names — joined while `[linear] mcp` configures the session, so a network-off
session reads and writes Linear and reaches nothing else) and, when Internet access is enabled, the egress proxy
(CONNECT/443, allow-list). The checkbox is the egress proxy's alone (ADR-0046, ADR-0157).

**A session's image is where its toolchain comes from.** A session's network is an `--internal` one whose only routes are
the proxies above, so a compiler, a linker or a package manager is either in the image or nowhere: an image build is the
step with internet, and what a session can build with is what that build installed and cached. An allow-list entry or the
Internet-access toggle changes which hosts a session reaches, never what it compiles with ([egress](egress.md)). The
image a session's container runs is **its project's**: `hs-<project>:<digest>` when the project carries a recipe at the
path its own `holosmith.toml` names (`docker/Dockerfile` by default), and `base_image` when it does not — the generic
`holosmith-base:<version>` by default, which carries pi, the delegation extension (`pi-subagents`), git, node and
certificates and no compiler. That file is the project's, committed with it and read from the project's checkout, so
moving the recipe is one edit in one repository ([project-file](project-file.md), ADR-0189). So a project that needs a toolchain gets it in
its own recipe, which its sessions' image is built from — on the first session that needs it, the base image first and
the project's tag after, one build at a time per machine, with the whole log under `<data>/images` and
`holosmith image build` for a machine that would rather build it before somebody's first turn
([configuration](config.md), ADR-0123, ADR-0124).

**Release and self-development.** The binary embeds the web app, migrations and the Docker build recipes. A release
artifact is built by the tree's own `scripts/build.sh`, which leaves `dist/<triple>/holosmith` and its digest beside it;
`scripts/smoke.sh` proves a candidate against the real daemon — a session whose container runs the helper with a
fake pi on its terminal — and the machine's lifecycle is
**`scripts/deploy.sh`**, a repository script rather than a verb — the binary is the server (ADR-0134). One run decides
its mode from bytes and walks that mode's phases: an **upgrade** is the candidate's gate (`--with-gate`), smoke, the
image builds, a drain, the release directory, the switch, a restart and a twenty-second poll, then the prune; a
**rollback** walks the release tree one step back. Migrations are expand/contract, so switching back is safe. A
promotion can also be pressed from the app: `POST /api/update` starts the candidate tree's own script in a transient
unit, and the tailnet is the authority that presses — [ADR-0110](adr/0110-a-promotion-is-a-pass-of-the-gate-in-a-transient-unit.md).

**A project is a repository directly inside `projects_root`** with a real `.git` directory; submodules and
`extensions.worktreeConfig` are refused with `422 git_not_directory`, because those are the shapes that cannot be
mounted safely. Worktrees are made under `<projects_root>/.worktrees/<id>`. The new-session form asks for the
project's directory name, the model and thinking level, and whether the session gets Internet access. Holosmith
publishes no route to a port a session's own process listens on: the control listener is the whole of its surface
(ADR-0151), and an agent's dev server is reachable only the way it would be without Holosmith.
