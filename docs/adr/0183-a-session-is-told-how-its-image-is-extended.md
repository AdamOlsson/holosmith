# A session is told how its image is extended

> **Amended by ADR-0200.** The one prompt section now also says a Sysbox session has an inner Docker daemon (no host
> socket or `ssh`), that `docker info` decides whether full verification runs in the session, and that the recipe
> installs Docker Engine with no `ENTRYPOINT` and the base's final `USER node`.

A session's agent is told what its container is — `HS_SESSION_ID`, the worktree, the missing daemon, the writable paths
(ADR-0155 D4) — and nothing about how to change it. So an agent that needs a tool it does not have reaches for
`apt-get` inside a container with no network, no daemon and no persistence, and the operator never learns that the answer
is the project's own recipe: `docker/Dockerfile` at the project root, which a session's image is built from
(ADR-0123 D1).

This record decides that **the sentence naming that answer lives in the same file**, `prompts/session.md`, written to
`<pi-home>/AGENTS.md` on every start. **It amends ADR-0155 D4** (the file now carries more than the container's
environment: one section on the one way to change it) **and ADR-0123 D4** (the agent is told this in-session, so the
recipe is not only a fact about the tag a session runs).

## D1 — One file, and it is the one a session already reads

The text is appended to `prompts/session.md` under its existing HTML-comment header, so `agent::INSTRUCTIONS` — one
`include_str!`, the repository's one copy — carries it and `write_instructions` writes it on every start beside the
environment facts. Nothing new is embedded, written or mounted. It stays **an environment fact and not a flow**: it says
where a tool goes and what the file must contain, and no step of a task.

**Rejected: a second file beside `settings.json`.** It would be a file pi does not read. `AGENTS.md` is applied across
working directories on every turn, which is why the environment facts are in it at all; a file next to pi's settings is
a file a session's agent opens only if something tells it to, and that something is the file this section is in — a
pointer whose only content is the address of its own target.

**Rejected: a doc baked into the base image.** It cannot describe the project. The recipe is the project's own file at
`<project root>/docker/Dockerfile`, and the image is shared by every project on the machine, so a document in it would
be a second copy of a rule whose subject is a directory it cannot see.

## D2 — The recipe starts with an `ARG`, because the tag is unreadable from inside

The section's snippet opens with both lines:

```dockerfile
ARG HOLOSMITH_BASE_IMAGE
FROM ${HOLOSMITH_BASE_IMAGE}
```

`projectimage::declared_arguments` fills the argument — `HOLOSMITH_BASE_IMAGE`, from the configured `base_image` or
`images::base_image()` — **only when the recipe declares it**, so an agent that writes a literal `FROM` is guessing at a
value it cannot read: the base's tag is the machine's config, no environment variable carries it into the container, and
the project's own recipe that a merged branch would extend is not the file it is editing. Declaring the `ARG` is what
makes the snippet correct without naming a tag, which is also why no tag appears in the text — the same rule `pins/`
holds for every pinned version.

Two rules in the section exist because a wrong recipe breaks sessions rather than failing them quietly: keep `pi` (a
start asserts the pinned version, so a recipe that replaces it is refused) and set no `USER` or `ENTRYPOINT`. The launch
passes `--user` when the tree names an owner, and it names the pty helper as the image's **command**, never as an
entrypoint — so a recipe's `ENTRYPOINT` would make the helper that entrypoint's arguments rather than the container's
main process (ADR-0137).

## D3 — The section says the recipe takes effect only after a merge, in a new session

The last paragraph is load-bearing and not a courtesy. The recipe is read from the **project's own checkout** under the
projects root and never from a session's worktree (ADR-0123 D1), so a recipe committed on `agent/<id>` changes the image
of the sessions started after it is merged and **never** the one that wrote it. An agent told only "put it in the
recipe" would report a tool as added while the container it is typing in keeps exactly the tools it had, so the section
tells it to commit, to say so to the user, and to continue the task where it is.

The tag's coverage is stated for the same reason: it is a content address over the recipe's bytes and the base's tag and
not over the files a `COPY` names, so a lock-file change belongs in the same commit as the recipe touch (ADR-0123 D2),
or the same tag names an image built from the old lock.

## D3a — The section names the project's file, because the recipe's path is the project's

**Amended by ADR-0189.** The recipe's path is no longer one this build spells for every project: the project's own
`holosmith.toml` states it in `dockerfile`, and `docker/Dockerfile` is only the default. So the section names
`/work/holosmith.toml` beside the recipe and says that **moving the recipe means editing that line in the same commit** —
an agent that moved a recipe and left the file alone would have written a file nothing builds, and the failure would
arrive in the next session as a build of the old path. The rest of the section is unchanged: the snippet, the `ARG`, and
the rule that a merged recipe takes effect in a new session.

## What is not measured

- **The wording.** `the_agents_file_is_the_products_instructions_and_a_second_start_rewrites_it` asserts that the
  embedded text names `docker/Dockerfile`, `holosmith.toml`, `HOLOSMITH_BASE_IMAGE` and `new session`, beside the four
  container facts it already asserts — presence, not phrasing, so a count of rules or a rewritten bullet is invisible to
  the gate.
- **A session reading the file.** That is a fact about pi in a container: a gate case for it would boot one session to
  read one file, which `case_agent_launch` already does for the container facts and does not do for this. What a
  session's agent does with the section — including whether it follows it — is the model's, and no gate measures a model.
- **A recipe an agent wrote.** Nothing here builds one. A recipe that does not build fails the next session through
  ADR-0124's build path, with the failing `RUN` in the row's `status_reason`, which is the answer the section promises
  and not a fact this change creates.

## Consequences

- `prompts/session.md` carries the section and is still the only copy: `agent::INSTRUCTIONS` embeds it and
  `AGENTS.md`'s `prompts/` row says what the file now holds.
- `docs/adr/0155-the-base-image-carries-the-delegation-extension.md` D4 and
  `docs/adr/0123-a-projects-recipe-decides-its-image.md` D4 each carry one amendment line pointing here.
- Only the **merged** recipe moves a tag, so an agent's recipe is a proposal on a branch like any other change — no
  route, verb or config key was added to build one from inside a session, and none is needed.
