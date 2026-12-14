# A project's own file

Every project carries a `holosmith.toml`, committed with it. It is the project's statement of which file its sessions'
image is built from — one key, one path — and it is read from the project's own checkout on the machine, never from a
session's worktree (ADR-0189).

```toml
# holosmith.toml — this project's own file, committed with it.
# The machine's config is a different file: ~/.config/holosmith.toml.
name = "myrepo"          # generated from the directory name; never read
dockerfile = "docker/Dockerfile"
```

**This is not the machine's config.** That one is `~/.config/holosmith.toml`, it holds `projects_root` and `base_image`
and every other machine setting, and it is dealt with in [config.md](config.md). The two files share a name because
both are one file a person edits, and nothing else: this one is inside a repository and travels with it.

## What the two keys mean

| key | what it does |
| --- | --- |
| `name` | **Generated and never read.** The directory is authoritative: it is the tag `hs-<name>`, the branch base, the container prefix and the backup bundle's name. Nothing checks it against the directory, so renaming the directory needs no edit here. |
| `dockerfile` | The recipe's path, from the project root: relative, with no `..`, not absolute. `DEFAULT_RECIPE` — `docker/Dockerfile` — when the file is absent or names nothing. |

**An unknown key is refused**, as it is in the machine's config, with the same position in the sentence: the create
answers `422 project_file` with `path:line:col: key: message` for each problem and a count under them. `doctor` prints
the same sentence as information and never as a failure — a machine whose project needs an edit still starts `serve`.

**The path is confined to the project** because it comes from a repository. `../elsewhere.Dockerfile` and
`/etc/Dockerfile` are both refused; a project may not name a file outside itself, because the tag's digest is taken over
whatever bytes it names.

## What a project without one does

It runs the recipe at the default path, `docker/Dockerfile` — and the base image when that is not there either: pi,
git, node and certificates, and no compiler. Nothing is refused for an absent file, and a `dockerfile` naming a path
that is not there goes straight to the base image — the project has no recipe yet.

A **dangling symlink** at the named path is a different answer and still a refusal (`422 unusable_image`): a link to
nothing is something at that path, and reporting it as absent would run the base image while the operator's file sat
there looking used.

## Who writes it, and when

| what | when |
| --- | --- |
| `holosmith project add <url>` | After the clone passes the create's refusals: the file is written and committed on the clone's checked-out branch, in one commit (`Add holosmith.toml`). **The clone is one commit ahead of its origin until you push it**, and the command says so on stderr. A clone that already carries the file is left exactly as it is, also said on stderr. |
| The app's **New project** | `POST /api/projects {name}` makes `projects/<name>` an empty repository on `master`, writes the file and makes the same commit. Nothing else is written, and a failure removes the tree so the press can be repeated. |
| You | Whenever the project's recipe moves. Edit `dockerfile` in the same commit as the move: a recipe at a path this file does not name is a file nothing builds. |

Both writers use the author pair a merge commit already carries (`holosmith <holosmith@localhost>`) and run git with
hooks and signing off, because a `pre-commit` hook is a program the machine would run on an agent's behalf.

## What it changes, and what it does not

The image is still `hs-<project>:<digest>`, where the digest is the SHA-256 of the recipe's bytes and the base image's
tag (ADR-0123 D2). **The file's own bytes are not in the digest**, so moving a recipe and editing the one line that
points at it produces the same tag — and the same image, since the bytes are the same. `holosmith image build <project>`
builds what the file names, `doctor` prints the tag it resolved, and a project's own CI can run `holosmith image run`.

A session's agent is told the file exists and that moving the recipe means editing it in the same commit (ADR-0183):
the container's `AGENTS.md` carries it, so an agent that needs a tool edits the right file rather than guessing at the
default path.

## Symptoms worth recognising

- **`422 project_file` on a create.** The sentence names the file and the position, usually an unknown key left over
  from a hand-written file or a `dockerfile` with a `..` in it.
- **Sessions still run the base image after a recipe was added.** The file names a different path than the recipe that
  was written, or the recipe was written in a session's worktree and not yet merged — the file is read from the
  project's checkout, so a branch's edit takes effect after the merge and in a new session.
- **`422 unusable_image` naming a path you can see.** It is a directory, a link to nothing, an empty file, or a project
  name Docker cannot spell as a repository.
