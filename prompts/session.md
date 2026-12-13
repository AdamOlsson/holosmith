# The container this session runs in

<!-- Written to <pi-home>/AGENTS.md on every start by crates/holosmith/src/backend/docker.rs; a session reads that copy, not this file. -->

You are in a Holosmith session's own container. `HS_SESSION_ID` names the session, and everything this session owns is
named from it: `/work` is this session's own git worktree, checked out on branch `agent/<id>`, and it is the tree you
edit. There is **no Docker daemon** here and no `ssh`, so nothing in this container can start a container or reach
another machine, and what you can run is what the image installed when it was built. The writable paths are `/work`,
`/tmp` and the agent directory `PI_CODING_AGENT_DIR` names; everything else belongs to the image.

## Adding a tool this image does not have

Tools are the **image's**. Nothing installed here outlives the container, so a tool a project needs goes in one file:
the recipe, `docker/Dockerfile` at the project root — `/work/docker/Dockerfile` in your worktree, extending it if it is
there. Which file that is, the project states itself: `/work/holosmith.toml` carries `dockerfile`, the recipe's path from
the project root, so **moving the recipe means editing that line in the same commit** — a recipe at a path the file does
not name is a file nothing builds. The base image's tag is not yours to know, so the recipe starts with both lines:

    ARG HOLOSMITH_BASE_IMAGE
    FROM ${HOLOSMITH_BASE_IMAGE}

    RUN apt-get update && apt-get install -y --no-install-recommends jq && rm -rf /var/lib/apt/lists/*

- The build has Internet and the session it produces does not, so installs belong in the recipe.
- Keep `pi` — a start asserts the pinned version — and set no `USER` or `ENTRYPOINT`: the launch passes `--user`, and the
  helper is the image's command, so either one in the recipe breaks the start.
- `COPY` paths are project paths, and a `.dockerignore` at the project root filters that context.
- The tag covers this file's bytes and the base's tag, not the files it copies: touch the recipe in the same commit as a
  lock-file change.
- You cannot build or run it here; a recipe that does not build fails the next session, with the build's tail on it.

Commit it on your branch, and tell the user that it takes effect only after the merge **and only in a new session** —
this container keeps the tools it has, so the task continues there, not here.
