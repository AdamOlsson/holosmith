# Companions are confined, content-addressed images that live with their session

A project's `holosmith.toml` may declare companion containers beside the session's own image: tools a project's agent
needs on the session's private network, such as a database or cache. The declaration is repository input, so it cannot
name arbitrary Docker arguments or a host path, and the containers are per-session resources that must not outlive the
session that started them.

## D1 — Typed declarations with confined recipes

`holosmith-core`'s `Companion` carries only `name`, `dockerfile`, optional logical `runtime` and logical `devices`;
unknown keys and free-form arguments are refused at the project-file parser, and runtime/device names resolve through
the machine's shared catalogues. `name` is unique per project. `dockerfile` is lexical-confined (relative, no `..`, not
absolute), and the broker additionally canonicalises the project root and the recipe target before reading: a symlink
whose target resolves outside the project is refused like a lexical escape, while an internal symlink to a file inside
the project is followed. The recipe is always read from the host project checkout, never from a session's worktree.

## D2 — One content-addressed image per companion

A companion's image is `hs-<project>-<name>:<digest>`, where the digest is the SHA-256 of three length-prefixed inputs:
the repository name (`hs-<project>-<name>`), the recipe's exact bytes, and the base image's tag. Including the
repository name keeps one project's companions distinct even with identical recipe bytes; including the recipe bytes
and base tag makes the tag move exactly when the companion's image definition does. The build uses the project root as
its Docker context, declares only the `HOLOSMITH_BASE_IMAGE`/`HOLOSMITH_RUST_IMAGE` arguments the recipe names, and
shares the machine lock, per-image lock and `<data>/images/<repository>.log` with project image builds.

## D3 — The session lifecycle owns companion containers

The controller's `Companions` seam resolves declarations from the host checkout and drives a `CompanionRunner` port; the
broker is the production adapter and the broker owns every container operation (`CreateCompanion`, `StopCompanions`,
`RemoveCompanions`). Every declared companion starts after the session container exists and before the agent attaches;
a start failure removes the partial companions and the session container, refusing the create. Explicit stop, delete
and resume carry the companions with the session. When the supervised agent exits on its own — cleanly or unexpectedly
— the current session's exit consequence stops its companions before the exit is recorded, so ports and devices are
released without waiting for a resume or delete. The broker's `StopSession`/`RemoveSession` also stop/remove companions
best-effort, continuing across individual companion failures and preserving both errors if the session operation also
fails; the explicit `StopCompanions`/`RemoveCompanions` operations likewise attempt every companion and report an
aggregate refusal naming what failed. Startup reconcile lists the companion container prefix as well as the session
container prefix, removing orphan companions by session id before orphan networks are removed.

## Consequences

- `Companion` and `CompanionSet` are the single typed project-file model; the broker composes all Docker arguments from
  them and has no free-form companion argv.
- Companion container names are `<prefix>c_<session_id>_<name>`, shared by the broker list/stop/remove paths and the
  controller's startup sweep.
- Lifecycle tests drive the `CompanionRunner` fake and the in-process broker fake; the real-daemon broker test reads the
  committed companion fixture project and a gate case runs it against the daemon, asserting image tags, aliases on
  `agents_<id>` and hardening.
