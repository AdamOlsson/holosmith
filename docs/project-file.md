# A project's own file

Every project carries a `holosmith.toml`, committed with it. It states which file its sessions' image is built from,
which host runtime its sessions request through the machine's runtime catalogue, and which host devices its sessions
and companions attach. It is read from the project's own checkout on the machine, never from a session's worktree
(ADR-0189).

```toml
# holosmith.toml — this project's own file, committed with it.
# The machine's config is a different file: /var/lib/holosmith/config.toml.
name = "myrepo"          # generated from the directory name; never read
dockerfile = "docker/Dockerfile"

[devices]
esp32 = { path = "/dev/ttyUSB0", gid = 993 }   # host path and optional group id

[session]
runtime = "sysbox"               # logical name; machine [runtimes] maps it to a host runtime
devices = ["esp32"]              # logical names from this file's [devices] table

[[companion]]
name = "firmware-runner"
dockerfile = "docker/firmware-runner.Dockerfile"
runtime = "sysbox"               # optional; default is runc
devices = ["esp32"]              # optional; same project [devices] catalogue
```

**This is not the machine's config.** That one is `/var/lib/holosmith/config.toml`, it holds `projects_root` and
`base_image` and every other machine setting, and it is dealt with in [config.md](config.md). The two files share a
name because both are one file a person edits, and nothing else: this one is inside a repository and travels with it.

## What the keys mean

| key | what it does |
| --- | --- |
| `name` | **Generated and never read.** The directory is authoritative: it is the tag `hs-<name>`, the branch base and the backup bundle's name. Nothing checks it against the directory, so renaming the directory needs no edit here. |
| `dockerfile` | The recipe's path, from the project root: relative, with no `..`, not absolute. `DEFAULT_RECIPE` — `docker/Dockerfile` — when the file is absent or names nothing. A project requesting `runtime = "sysbox"` installs Docker Engine in this recipe (this repository's `docker/Dockerfile` installs Docker CE, CLI, containerd, buildx and compose from Docker's pinned repository with the `docker` shim), keeps `pi` at the pin, sets no `ENTRYPOINT`, and keeps the base's final `USER node`. |
| `[session] runtime` | Optional logical runtime name for the project's sessions. Default is `runc`. The machine's `[runtimes]` in `/var/lib/holosmith/config.toml` maps it to a host Docker runtime; an unmapped or unavailable name is refused at create. A mapping to `sysbox-runc` runs the session in Sysbox with `session-init`, an inner Docker daemon backed by `<data>/sessions/<id>/docker`, and the Docker CLI shim; the host must offer `sysbox-runc` and the machine must opt into the mapping, as [config.md](config.md) describes. When that inner daemon answers `docker info`, the session runs the full `scripts/verify.sh` including the daemon, network and image cases; a plain session has no daemon. This repository's own file requests `sysbox`. |
| `[devices]` | Optional table of approved device bindings for this project, keyed by logical device name: `path` (required, absolute host path), `gid` (optional integer group id added with `--group-add`) and `projects` (optional allow-list kept from the machine table's schema). The broker reads this table from the host project checkout and resolves requests against it. |
| `[session] devices` | Optional array of logical device names from this file's `[devices]` table. Each must be mapped there and either unrestricted or allow-listed for this project; an unmapped, unknown or restricted name is a hard refusal. An absent host path (or a Docker create refusal of the device arguments) triggers **device fallback** on every provision: the session starts without any requested devices (all-or-nothing), and a new user-initiated create records a **device notice**; companion `devices` still refuse. |
| `[[companion]]` | Optional one or more companion containers, each with a unique `name`, a `dockerfile` confined to the project, and optional logical `runtime`/`devices` resolved through the machine `[runtimes]` catalogue and this project's `[devices]` table. Every declared companion starts with every session of the project, joined to that session's `agents_<id>` network under its own name alias; a companion start failure — including a device attachment failure — refuses the create and rolls the partial resources back (**device fallback** does not apply to companions). Companions stop, are removed and restart on resume with their session, and stop when the session's agent exits on its own. Their image is `hs-<project>-<name>:<digest>`, the digest being the SHA-256 over the length-prefixed repository name (`hs-<project>-<name>`), the length-prefixed recipe bytes and the base image's tag, built under the same per-image lock and `<data>/images/<repository>.log` as a project image. |

Logical runtime and device names are lowercase letters, digits, `-` and `_`, starting with a lowercase letter, at most 64
characters. A runtime is a logical name mapped by the machine's `[runtimes]` table; a device binding (`[devices]`) is
this project's own host mapping, and `[session] devices` / companion `devices` select from it. The broker resolves them
to `--runtime`, `--device` and `--group-add` at create. Because a device binding names a host path and group id and is
committed in the repository, a project file is a trust boundary: only add repositories whose device table you trust.
Devices are attached at container creation, so a device that appears after the container is running needs a **resume or
recreate**. Every provision — a new create, a resume, startup recovery and update repair — tries the session's full
`[session] devices` set once; when a mapped host path is absent or Docker refuses the device arguments, the session
starts without any requested devices (**device fallback**, all-or-nothing; never partial), and a new user-initiated
session records a **device notice** naming the omitted logical devices in requested order. Resume, startup recovery and
update repair record no notice; unknown, invalid or restricted device configurations still refuse, and companion
`devices` still refuse. Plug the device in and resume or recreate to attach it. The broker mounts the host `/dev` tree
read-only (ADR-0218), so a *host* device path outside `/dev` and outside Compose's existing mounts is not visible to the
containerized check and is reported absent — triggering fallback; paths under Compose's existing mounts (such as
`/var/lib/holosmith`) or in the image can still exist. `holosmith image run` does not apply the file's `[session]`
runtime or devices: it is the standard default runtime shape for CI.

**An unknown key is refused**, as it is in the machine's config, with the same position in the sentence: the create
answers `422 project_file` with `path:line:col: key: message` for each problem and a count under them. `doctor` prints
the same sentence as information and never as a failure — a machine whose project needs an edit still starts the
controller.

**The path is confined to the project** because it comes from a repository. `../elsewhere.Dockerfile` and
`/etc/Dockerfile` are both refused; a project may not name a file outside itself, because the tag's digest is taken over
whatever bytes it names. Companion recipes are confined the same way and their symlinks are checked too: the project
root and the recipe target are canonicalised, and a recipe that is a symlink resolving outside the project is refused.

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

A session's agent is told the file exists, that moving the recipe means editing it in the same commit, and that the
project's `[devices]` bindings live there (ADR-0183): the container's `AGENTS.md` carries it, so an agent that needs a
tool edits the right file rather than guessing at the default path.

## Symptoms worth recognising

- **`422 project_file` on a create.** The sentence names the file and the position, usually an unknown key left over
  from a hand-written file, a `[devices]` entry with a bad path/group or an uppercase logical name such as `ESP32_0`,
  or a `dockerfile` with a `..` in it.
- **Sessions still run the base image after a recipe was added.** The file names a different path than the recipe that
  was written, or the recipe was written in a session's worktree and not yet merged — the file is read from the
  project's checkout, so a branch's edit takes effect after the merge and in a new session.
- **`422 unusable_image` naming a path you can see.** It is a directory, a link to nothing, an empty file, or a project
  name Docker cannot spell as a repository.
- **The broker refuses a runtime or device configuration with a logical name in the sentence.** Add the runtime
  mapping to `/var/lib/holosmith/config.toml`'s `[runtimes]`, add the device binding to this project's `[devices]`,
  or widen the device's `projects` allow-list. A `sysbox` request needs Sysbox installed on the host and
  `sysbox = "sysbox-runc"` under `[runtimes]`; the broker refuses a create whose runtime is unavailable or unmapped,
  while `doctor --quick` reports it as `info` and `--full` as `fail`. An unknown, invalid or restricted device is
  likewise refused. An **absent** device path (or a Docker create refusal of the device arguments) does not refuse the
  session: every provision falls back to starting without any requested devices, and a new user-initiated session
  records a **device notice** naming the omitted logical devices until acknowledged; resume, startup recovery and
  update repair record none. Plug the device in and resume or recreate to retry the full set, and run `doctor --full`
  to name missing paths.
