# A project states its recipe in its own committed file

A project's session image was resolved from a path written in this binary: `projectimage::RECIPE`,
`docker/Dockerfile` (ADR-0123 D1). One path for every project, on every machine, and no way for a project to say
otherwise — a project that keeps its recipes under `images/`, or has two of them, had no answer but a symlink.

This record decides that **the path is the project's own setting, in a file the project carries**:
`<projects root>/<name>/holosmith.toml`, committed with the repository, generated when the project is created and read
by the resolver. It amends ADR-0123 D1 (the recipe's location) and ADR-0183 (what an agent is told about it).

```toml
# holosmith.toml — this project's own file, committed with it.
# The machine's config is a different file: ~/.config/holosmith.toml.
name = "myrepo"          # generated from the directory name; never read
dockerfile = "docker/Dockerfile"
```

## D1 — The file lives in the project's repository, not on the machine

The recipe is already a project's own file in a project's own repository — that was ADR-0123 D1's reason for the
location, and it is the reason for this file too. A path beside the recipe it names is reviewable in the same diff as
the toolchain change, arrives with a clone, and is what an agent sees in its own worktree. A machine-level key would be
the thing ADR-0123 D1 rejected: a setting an operator keeps elsewhere, which the machine has to be edited for whenever
the recipe moves.

**This is not ADR-0123 D1's rejected "a config key naming the image".** That rejection is about the *image*: a
per-project override of `base_image` would be a second source of truth for what a project needs, kept on the machine,
and it would name an artifact rather than the file an image is built from. This file names a **path inside the project
it is part of**: it travels with the repository, it is edited in the repository, and what it changes is which file the
project's own build reads — the resolver still composes `hs-<project>:<digest>` from the bytes it finds, so no image is
named anywhere.

**It is read from the host checkout and never from a session's worktree**, for ADR-0123 D1's reason unchanged: an
agent's edit to the file takes effect after the merge and in a new session, and never in the session that made it.

## D2 — `name` is generated and never read

The directory is authoritative for a project's name: it is the tag `hs-<name>`, the branch a session's worktree hangs
off, the container prefix, the network's name and the backup bundle's. A `name` key that had to agree with the
directory would refuse a project for a fact nothing reads — a rename, a `git mv` of a checkout, a file copied between
two projects — so there is **no mismatch check**: the key is generated from the directory name when the file is
written, and the resolver ignores it.

## D3 — `dockerfile` is confined to the tree

`dockerfile` is a path relative to the project root, and a path that is absolute or holds a `..` component is a refusal
(`422 project_file`, with `config::Problems`' position: `path:line:col: key: message`). This is a **trust boundary and
not a style rule**, and it is new: until this file, every path in this build's hands was the operator's. Now the
repository supplies one. Without the rule, a repository could name `/etc/passwd`, and the resolver would take the tag's
digest over bytes outside the project — on a machine whose projects are other people's code, and where `project add`
clones whatever URL it is given.

An absent file is not a refusal: the resolver reads the default recipe, `DEFAULT_RECIPE` (`docker/Dockerfile`), exactly
as it did before this file existed, and the base image only when that path is not there either. A `dockerfile` naming a
path that does not exist is the base image one step earlier — the project has no recipe yet. **A dangling symlink at
the named path is still a refusal** (`422 unusable_image`, `Unusable::NotAFile`), and that is the existing rule and not
repealed here: `resolve` reads the path with `symlink_metadata`, so a link to nothing is something at that path rather
than a file that is not there, and a session that ran the base image over an operator's broken link would say nothing
while their file sat there looking used.

## D4 — The digest is unchanged, so a moved recipe with the same bytes keeps the tag

`hs-<project>:<digest>` is still the SHA-256 of the recipe's bytes **and** the base image's tag, length-prefixed
(ADR-0123 D2). Nothing about the file is in it — not its name, not its text, not the fact that a file named it. So
moving a recipe and editing the one line that points at it produces the same tag, and the image it names is the same
image; two projects with byte-identical recipes over one base still carry their own tags, because the name is in the
tag's repository half. Keying the digest on the path as well would make a rename rebuild for nothing.

## D5 — Writing the file is a commit, and `project add` is then one ahead of its origin

Both writers write the file and commit it, with `container::IDENTITY`'s author pair and `-c core.hooksPath=/dev/null
-c commit.gpgsign=false` — the flags every command this build runs in a project repository carries, because a
`pre-commit` hook is a program the host would run on an agent's behalf, and a machine whose git has no `user.name` would
otherwise fail to write the commit at all.

- **`holosmith project add <url>`** clones, refuses, and then writes the file into the clone's checked-out branch as one
  commit (`Add holosmith.toml`). **The clone is therefore one commit ahead of its origin until the operator pushes**,
  and the command says so on stderr. A clone that already carries a `holosmith.toml` is left exactly as it is, said on
  stderr: the file is the repository's, and this build writes one only where there is none. stdout stays the name
  alone, because `name=$(holosmith project add <url>)` is what that line is for.
- **`POST /api/projects {name}`** makes an empty repository on `master` — explicitly, because `[merge] targets` already
  lists `master` and the machine's `init.defaultBranch` must not decide the branch a merge has to find — writes the
  file and makes the same commit. Nothing else is written, and any failure removes the tree so the press is retryable.

Diverging from origin is the price of a file that is the project's own and is committed with it; the alternative — the
file generated and left uncommitted, or generated at session start — would make it a fact about the machine's working
copies rather than about the repository, and it would be invisible to everyone who clones.

## D6 — The app can make one project, and it needs a list to offer it

The New project sheet's press was graphics with no route behind it (`POST` had no project create). It has one now, and
one read beside it: `GET /api/projects` answers the names `holosmith project list` prints — the same
`worktree::projects`, so a name the command prints and a name the form offers are one answer. Without it a project with
no sessions could not be selected in the New session sheet at all, which is the state a project is in the moment it is
made.

**A non-empty address is answered in the page, not at a route.** A clone takes as long as a clone takes, so it belongs
to a job with progress rather than to a request that holds; the sheet says one sentence naming
`holosmith project add <url>` and the field to leave empty. Cloning from the app is its own change.

## What is not measured

- **A session reading the file.** That is `case_agent_launch`'s subject and no gate measures what an agent does with
  the text (ADR-0183). `prompts/session.md` names the file and the single edit a moved recipe needs.
- **A clone pushed to a remote.** The gate's `project add` cases clone a local repository and assert the commit; what
  an operator's push does with it is git's.
- **A repository that names a path outside itself.** `case_project_file` measures the refusal through `doctor` and the
  unit tests measure it through the reader; no case runs a hostile repository at a boot.

## Consequences

- `crates/holosmith/src/projectfile.rs` is the reader, the two writers and the renderer; `projectimage::resolve` reads
  it, so every caller of `resolve` — the container step, `doctor`, `image build`, the create's refusal — follows the
  project's own path without knowing about the file.
- `projectimage::RECIPE` becomes `projectimage::DEFAULT_RECIPE`, and `projectfile::FILE` names the file: one spelling of
  each. `scripts/project-image.sh` reads the same key from the same file in shell, so this repository's tag and its
  gate's image stay one string.
- `http::error` gains `422 project_file` (the file's own sentence) and `409 project_exists`; `web/src/copy.ts` gains
  `project_file` in `PROJECT_REFUSALS`, so the page prints the sentence and not the code.
- `docs/project-file.md` is the operator's page; `GLOSSARY.md`'s **Project file** is this file and **Config** stays the
  machine's.
- This repository carries its own `holosmith.toml` naming `docker/Dockerfile`, and `tests/images.rs` reads it through
  the reader, so the file and the resolver cannot drift.
