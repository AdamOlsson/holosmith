# Configuring Holosmith

One TOML file per machine, `~/.config/holosmith.toml`, read by every verb (`serve`, `doctor`, `status`, `image build`,
`hub host`, …) and by `scripts/deploy.sh`, which is the machine's only writer of it (ADR-0134). `~` is the home **of the account the command runs as**, read from the password
database rather than from `HOME` — which is why a `sudo` cannot quietly point a command at another account's file:
a root invocation is refused before anything is read. Your state is the root — `HOLOSMITH_ROOT`, default
`~/.local/share/holosmith` — one directory holding the data root, the release tree and the projects; the config
deliberately sits outside it, because it is the one file a person edits and the root is the state a backup
carries. `--config PATH` names another file, and `--root DIR` moves the state and only the state; a file you named
that does not exist is an error, while a missing default path means the built-in defaults.

This is the **machine's** file. A project has a file of its own with the same name — `holosmith.toml` in the project's
repository, which names its image recipe — and that one is [project-file.md](project-file.md)'s subject, not this
page's (ADR-0189).

A uid with no password entry — a container started with `--user <uid>`, say — has no home to derive either path
from, so the defaults become `/.config/holosmith.toml` and `/.local/share/holosmith`. Nothing unprivileged can
write those, which is the point: name the paths with `--config`, `--root` or `HOLOSMITH_ROOT` instead of getting a
tree somewhere you did not choose.

```bash
holosmith config show       # the resolved config, defaults and all, as valid TOML
holosmith config validate   # every problem in the file, at once
holosmith config edit       # $VISUAL or $EDITOR, then validate what was saved
```

The built-in defaults, the file, and then the command line: `--port` moves the control listener **and** the control
origin's port together, `--data-dir` replaces the data root. Nothing else is a flag (ADR-0006).

Three rules hold for the whole file:

- **An unknown key is a problem**, never ignored — a typo must not silently fall back to a default.
- **Every problem is reported at once**, each as `path:line:column: key: message`, so one run of `config validate`
  is one pass at the file.
- **Unset optionals are printed as comments** (`# owner unset`), never omitted: a key that disappears reads as a
  fallback, and `config show` output re-reads as the same value.

The sections below are the keys by what they decide. Types are TOML types; *duration* means a string with a unit —
`"1500ms"`, `"10s"`, `"2m"` — because a bare number does not say which unit it means.

## Which half of the system this machine runs

| Key | Type | Default | Meaning |
|---|---|---|---|
| `role` | string | `"both"` | `hub`, `server` or `both`. A **server** runs sessions (Docker, git, a projects root). A **hub** forwards to servers and runs no containers. Every role answers the same paths. |
| `backend` | string | `"docker"` | `docker` or `stub`. What `serve` runs unless `--backend` names another for this run. `stub` provisions nothing outside the process, so it needs no daemon and no repository. |

A deploy adds its half to the role: `scripts/deploy.sh --role server` on a `hub` machine leaves it `both`, and the
reverse — and a fresh machine, whose config is the defaults' `both`, ends at `both` whatever half its run installs. So a
**hub** is a machine whose config says `role = "hub"` before the deploy runs: `--role hub` alone keeps a fresh install's
images off, and the preflight still asks its Docker and git questions with the role the file holds. Nothing is refused
over a role.

## Where it listens, and what it answers to

| Key | Type | Default | Meaning |
|---|---|---|---|
| `control_listen` | address | `"127.0.0.1:8080"` | The control listener: API, event streams, embedded app. Any `host:port`. Port `0` asks the kernel. |
| `control_origin` | origin | `"http://localhost:8080"` | The origin a browser reaches the control listener on. Every request that changes something must carry one of them as its `Origin`, and it is the origin the app is told to use. `http(s)://host[:port]`, no path, query or fragment. When the host is one of the loopback names (`localhost`, `127.0.0.1`, `[::1]`), the other two are accepted as well, so a bookmark by IP works; any other host is that one origin and nothing else. The `Host` allow-list is a separate rule: `[::1]` must also be listed in `allowed_hosts` before a request carrying that `Host` is answered. |
| `allowed_hosts` | string array | `[]` | The `Host` values this machine answers. Each is a bare name (`letters`, digits, `.`, `-`, `_`) or a bracketed IPv6 literal — no scheme, no path, no port. `localhost` and `127.0.0.1` are always allowed, so a default build serves its own app out of the box; `[::1]` is not, and a machine that wants it lists it. Duplicates are refused. |
| `owner` | string | unset | The tailnet login requests must come from. When set, a request carrying a `Tailscale-User-Login` header must match it exactly, and two values for that header are refused. A request with no such header — direct access, not behind `tailscale serve` — passes, so this is a check on the proxy in front, not an alternative to tailnet ACLs. |
| `machine_name` | string | `"local"` | What this machine calls itself: the path segment a forwarded call is built from (`/api/hosts/<name>/sessions/<id>`) and a key of `/api/health`, so a page can label its own row. Lowercase letters, digits and `-`, at most 63 characters. `local` is the reserved word for *the machine whose page this is*; a multi-machine deployment sets it to the registry row's own name, and a mismatch is a `404 unknown_host`. |

The four browser-facing checks — `bad_host`, `bad_origin`, `bad_client`, `bad_owner` — are decided by these keys and
applied to every route but the health probe. There is one more rule they do not cover: a machine accepts forwarded
calls from another machine only if that peer's **tailnet node name** is in `allowed_hubs` (see
[Several machines](#several-machines)).

## Where its files live

| Key | Type | Default | Meaning |
|---|---|---|---|
| `data_root` | path | `"~/.local/share/holosmith/data"` | The data root: `app.db` and its WAL, session directories, `secrets/`. Absolute, and must not be equal to or inside `projects_root`. |
| `projects_root` | path | `"~/.local/share/holosmith/projects"` | The projects root. Each project is a **repository directory directly inside it** (`<projects_root>/<project>` with a `.git` directory), and session worktrees are made under `<projects_root>/.worktrees/<id>`. Absolute, and must not be equal to, inside, or a parent of `data_root` — deleting data must never touch a repository. |
| `docker_host` | string | unset | The daemon `docker -H` talks to: `unix://…`, `tcp://…` or `ssh://…`. Unset means the client's own default (`DOCKER_HOST`, else `unix:///var/run/docker.sock`). An `ssh://` daemon is a complaint in the preflight rather than a pass, because the checks that need a container cannot run. |

`<data_root>/secrets/keys.toml` (mode 0600) is **not** a config key: `holosmith key set <id>` owns it, and `key list`
never prints a value. It has three tables. `[providers]` holds the model-provider keys the key proxy swaps in, and
`[sessions]` the dummy key each live session spends; `[tools]` holds one key per tool host — `linear` is the one this
build knows, so `key set linear` stores it, `holosmith proxy mcp` spends it, and `key revoke linear` forgets it — and
the table is written only while it holds a key, because the release before this one refuses a file that names it, so a machine holding a tool key has to
`key revoke` it before switching back (ADR-0098). A tool is not a provider: it has no model row and nothing in
`models.json` names it. A `[providers]` row whose id names a tool is a row an operator added by hand before the tool
table existed: it is read as a tool key, and the next write of the file — any `key set`, or a boot that starts the key
proxy, which prepares the file it mounts — moves it into `[tools]`.

## What a session's container is

| Key | Type | Default | Meaning |
|---|---|---|---|
| `base_image` | string | `holosmith-base:<version>` | The image Holosmith owns and projects extend: what a session runs **when its project carries no recipe of its own**, the base a project's own recipe builds on, and what a deploy's images phase builds (`holosmith image build --product`, one call). Non-empty. **A session has no network, so what it can run is exactly what its image installed and cached at build time** — an image build has internet and a session does not — which is why a toolchain a project needs goes in that project's image rather than in a key. A project whose own [project file](project-file.md) names a recipe — `docker/Dockerfile` unless it says otherwise — runs `hs-<project>:<digest>` instead, where the digest covers the recipe's bytes and this key's tag; Holosmith reads that recipe, names that tag, says in `doctor --quick` whether the image is built, and **builds it on the first session that needs it** — the base first, the project's tag after, one build at a time per machine, with the whole log under `<data>/images` and the failure's tail on the row (ADR-0123, ADR-0124). `holosmith image build <project>` is that build on its own, and `holosmith image build --base` pre-warms this image so a fresh machine does not pay for it inside somebody's first turn. The default is the generic image at this binary's version, which is what a deployed machine already has and which carries pi, the delegation extension (`pi-subagents`, at `pins/subagents.txt`'s version), git, node and certificates and **no compiler**. Point it at an image built by hand — `pi-agent:local`, or one you built and tagged yourself — and the images phase and `doctor --quick` both say the image this binary built is not the one a session will use. |
| `container_cpus` | integer | `2` | Whole CPUs per session container. Docker reads `0` as unlimited, so the floor is 1. |
| `container_memory_mb` | integer | `4096` | MiB of memory per session container. At least 1. |
| `container_pids` | integer | `512` | Process count per session container. At least 1. |
| `container_prefix` | string | `""` | Prepended to every session **container** name, which is otherwise `s_<id>`. Empty, or lowercase letters/digits/`_`/`-`/`.` starting with a letter or digit and **ending in `_`** (so `smoke_` gives `smoke_s_<id>`). This is how a smoke run's names cannot collide with a machine's own. |
| `network_prefix` | string | `""` | The same for session **network** names (`agents_<id>`), with the same alphabet. Two keys because two different sweeps read the two names. |

### Running one command in that container

`holosmith image run <project> -- <cmd>` runs one command in the image the project's sessions run, in the shape above:
no network, the capability set dropped, `no-new-privileges`, the three limits, the data root's owner as the user, and
the project's checkout writable at `/work` (a `--work DIR` runs in another directory instead). It is for a project
that wants to check its image in its own CI, where a session cannot go: a session needs a model and a provider key.
The image is built first when its tag is not there — the same build, the same lock and the same `<data>/images` log a
session's first start uses — and the verb exits with the command's own status, so a pipeline reads what the command
said. Nothing is written: no session, no network, no event log. It is one `docker run`.

The line it used is printed on stderr, so the command's own stdout stays the command's and a pipeline that cannot have
holosmith can carry the line instead:

```text
docker run -i --rm --init --cap-drop ALL --security-opt no-new-privileges --workdir /work --cpus 2 --memory 4096m \
  --pids-limit 512 --user 1000:1000 --network none -v /srv/holosmith/projects/foo:/work hs-foo:<digest> npm ci
```

`--user` is the data root's owner (ADR-0087), and it is the flag a hand-written copy gets wrong: root passes, the
image's own user passes, and the invoking uid — the one a session uses, which may have no passwd entry inside the
image — is the one that shows whether the image can write the tree it is given.

### What the agent is configured with

| Key | Type | Default | Meaning |
|---|---|---|---|
| `[agent] subagent_checkpoint_ms` | integer | `600000` | How long before `subagent_timeout_ms`'s deadline a delegated run is asked to checkpoint and stop: finish the current tool call, report what changed and what is unrun, and start no new work. Milliseconds, and the unit is in the key's name. |
| `[agent] subagent_timeout_ms` | integer | `3600000` | The run-level deadline a delegated piece of work defaults to when the launch names none. Milliseconds, and the unit is in the key's name. |

The delegation extension (`pi-subagents`) is in the **base image**, so a project that extends the base has it, and a
session's launch line loads it with `-e` from the image's own global package directory: nothing is read from the pi
directory of the account running `serve`, and there is no per-session choice about it. **Whether an image carries it is
asked of the image**, once per image per process, before the launch (`docker run --rm --network none --entrypoint test
<image> -d /usr/local/lib/node_modules/pi-subagents`): a project's own recipe may be built from something else, and pi
given an `-e` for a path that is not there prints one error and exits instead of starting, so the two words are passed
only to an image that answers yes. The launch line records the answer — `(pi <version>, subagents present|absent)` —
and a probe that cannot run counts as absent, because a session without the tool beats a session that will not start.
What the agent directory holds instead is a rendering: these two values are written to
`<data>/sessions/<id>/pi-home/extensions/subagent/config.json` on **every** start, beside `models.json`, `mcp.json` and
`gitconfig`, in pi-subagents' own shape — `timeoutMs` and `checkpointBeforeDeadlineMs`, bare integers. The file is
written even on an image that carries no extension, where it is inert: it is this machine's two values and not a
statement about the image, and the file's presence is what keeps the rendering out of a per-session question.

The extension validates the file when it loads, and neither value is a switch: `checkpointBeforeDeadlineMs` must be a
positive integer no larger than 2147483647, and one that breaks a key it refuses fails the **extension's** load rather
than the session — pi prints the sentence and starts anyway, so what a bad value costs is the delegation tool for that
session. A `timeoutMs` the extension cannot use is ignored and the launch's own deadline applies.
## What a session may reach

| Key | Type | Default | Meaning |
|---|---|---|---|
| `network_default` | boolean | `false` | Whether a new session's "Internet access" checkbox starts checked. The create request still decides per session. |
| `[egress] allow` | string array | `[]` | The domains the egress proxy lets a session reach, through `CONNECT` on 443. Lowercase bare domains: no scheme, port, path or wildcard; duplicates refused. Empty means a session has **no** Internet. |
| `[linear] mcp` | string | `"off"` | Whether a session's agent is configured with Linear's MCP tools: `off` writes no MCP configuration at all, `readonly` points it at the read-only endpoint (its read tools, no create or update — the key's own permission in the workspace is the other half), and `write` uses the full endpoint. The file is written into the session's `pi-home` on every start and removed when the key says `off`; it names the MCP proxy and the session's dummy key, so it carries no credential (ADR-0100). **The same word is the MCP proxy's join**, so `off` is also the one mode whose sessions cannot reach Linear at all (ADR-0157). The server it writes is named `holosmith-linear`, not `linear`, because pi lets a repository's own `.pi/mcp.json` replace a global entry of the same name and a session's file is the global scope: the machine's entry cannot be replaced by a repository's (ADR-0102). A mode set with no key stored answers every Linear call `503`, which `doctor --full`'s `linear` line reports. |

A session's network is `--internal`: the only ways out are the key proxy (provider calls, with a per-session dummy
key), the MCP proxy (a tool's host, with the same dummy) and, when Internet access is on, the egress proxy for the
allow-list. The key proxy is joined either way, because a model call must work with the checkbox off; the MCP proxy is
joined by `[linear] mcp`, so a session whose agent is configured with Linear reaches that one host through that one
container whatever its row says about Internet access; the egress proxy is the checkbox's alone (ADR-0099, ADR-0157).
That is why a tool's key is spent through a container of its own rather than as a route on the key proxy, and why the
exception is a narrow one: one container, one host, the endpoints the tool table names, and the real key spent by the
proxy and never in a mount. Provider and tool keys never enter a container (ADR-0045, ADR-0048, ADR-0098).

The `mcp.json` that `[linear] mcp` writes and the MCP proxy's join are **one answer**: `off` writes no file and leaves
the proxy off the session's network, and `readonly`/`write` do both. That is why `off` writes no file rather than a
disabled entry, and why the file is rewritten on every start — a resume after `write → off` has to come back with
neither (ADR-0100, ADR-0157).

## When a session stops, and what it costs

| Key | Type | Default | Meaning |
|---|---|---|---|
| `max_live_sessions` | integer | `3` | How many sessions may be live at once (starting, idle or running). At least 1. A create **or a resume** at the cap evicts the least recently used **idle** session, or is refused `409 cap_reached` when nothing is idle (ADR-0024, ADR-0154). |
| `idle_stop_min` | integer | `30` | Minutes a session's terminal may be quiet before the sweeper stops it. **`0` is the off switch** (no sweeper). Minutes are whole, and the sweeper ticks every five seconds. Quiet is the **recorded terminal output**, not the row's age alone: a session whose terminal has produced a chunk inside the bound is left alone, and so is one with a terminal pane attached, because a session somebody is reading is never swept (ADR-0141). |
| `stopped_ttl_days` | integer | `7` | Days a `stopped` session is kept before the expiry sweep deletes it and its worktree. At least 1 (ADR-0070). |
| `min_free_gb` | integer | `20` | Free space, in whole GB, this machine must have on the data root. It is a **preflight** floor — `serve` refuses to boot below it and `doctor` reports it — and the create and the resume answer `507 disk_floor`. `0` disables the floor. |
| `session_disk_soft_gb` | integer | `20` | A per-session soft cap on the worktree's size. Past it the session is stopped with reason `disk_quota`. **`0` is the off switch** (no watchdog). The worktree's size includes `target/` and `node_modules/`, so a large project should raise this rather than rebuild on every resume (ADR-0069). The default is 20 because offline builds made a session's full command set normal: one Rust session's `target/` measured **9.2 GB** after `cargo build --locked`, `cargo clippy --all-targets` and `cargo test --no-run`, and **9.6 GB** after both musl release builds. Against the 10 this key used to default to, that is 0.4 GB of headroom — less than the checkout the same worktree holds outside `target/` — so the next configuration or the next build crosses it (ADR-0107). |
| `project_backup` | boolean | `false` | Take one verified backup bundle of the project per day (ADR-0034). |

## Git: what a merge and a publish touch

| Key | Type | Default | Meaning |
|---|---|---|---|
| `[merge] targets` | string array | `["main", "master"]` | The branches a session's work may be merged into, written on the host. Each must be a plain branch name (no whitespace or control characters, no `..`, no `@{`, no leading `-`, none of `~^:?*[\`, no empty component, no component beginning with `.` or ending in `.lock`); duplicates refused. Naming a branch a repository does not have is not refused here — it surfaces at the merge. |
| `[publish] remotes` | string array | `[]` | The remotes a session branch may be pushed to. Each is a remote name: letters, digits, `.`, `_`, `-`, not starting with `-`; duplicates refused. Empty **disables** publishing (ADR-0066). |

**The delete sheet does not read `[merge] targets`.** Its warning asks whether a session's commits are on an existing
local `main` or `master` — the two conventional mainline names — and falls back to the branch's ahead count when a
repository has neither, so a project whose mainline is another name still warns (ADR-0190). The key stays a merge's
policy: where a session's work *may* be landed.

All git work happens on the host: a session gets a worktree and an `agent/<id>` branch, and the server merges,
diffs, snapshots and publishes. No container owns the repository.

## Several machines

| Key | Type | Default | Meaning |
|---|---|---|---|
| `machine_name` | string | `"local"` | See [above](#where-it-listens-and-what-it-answers-to). On a multi-machine deployment it is the **same string** as the hub's registry row for this machine. |
| `hosts_seed` | path | unset | An optional `hosts.toml` read at every boot and merged into the host registry, the file winning on conflicts, so one file copied to every machine keeps the lists aligned (ADR-0073). Absolute. A missing or malformed file is one `warn` and touches no rows. Unset means no seed is read. |
| `allowed_hubs` | string array | `[]` | Which machines may send this one forwarded calls, by **tailnet node name** (the short name — `hub` out of `hub.tailnet1a2b.ts.net`, not the login). Verified by asking the local daemon about the peer's address, never by trusting a header (ADR-0075). **Empty means "no machine-to-machine check"** — the operator has chosen tailnet ACLs. With a non-empty list, a peer at loopback is always admitted (that is what `tailscale serve` connects from) and any other peer must be named here. |

The registry itself is not in this file: rows are `POST /api/hosts` (`holosmith hub host add <name> <url>`) or the
seed. A row's `url` must be `http(s)` with a MagicDNS name or an address in `100.64.0.0/10`, and a port.

## Releases and upgrades

| Key | Type | Default | Meaning |
|---|---|---|---|
| `keep_releases` | integer | `5` | How many release directories an upgrade leaves behind. At least **2**, because a prune always keeps the live release and the one behind it — the rollback target — and those two count towards the number. `0` is not "keep everything" (ADR-0084). |
| `[update] enabled` | boolean | `true` | Whether a promotion may be started from a request on this machine: `POST /api/update` starts it, and `GET /api/update/candidate` — the page's read of what a press would make live — is refused with the same sentence while this is `false`. **`true` is the default: the key is a kill switch, not an opt-in** (ADR-0112). A promotion runs the gate and restarts this machine's own service, and the authority it spends is the one the route already has — the tailnet's ACLs through `tailscale serve` (ADR-0110 D1) — so a machine answers the route unless its operator wrote `false`. It is **not** the same question as `[update] source`: an unset `source` is a machine with no candidate (`404 no_candidate`, one sentence per shape, each naming the repair), where `false` here is a machine that would refuse even a checkout it could name. The two keys are therefore not cross-checked: `enabled = true` with no `source` is a valid file. A `hub` answers the route with a `403` whatever this says — it has no release tree and no Docker for the gate's container. |
| `[update] source` | path | unset | The checkout a promotion reads before it runs, to name what it would make live. The candidate is that checkout's `master`, which has to be the branch checked out — a tree left on another branch or on a detached `HEAD` is refused rather than promoted — and the tree must be clean, untracked files included, because a build from a tree holding files the commit does not have is one nobody can reproduce. Absolute, and it must name an existing directory; a relative path would mean whatever directory `serve` was started in. A promotion's job is the one that reads it: the candidate is `master`'s commit, the tree's own `scripts/deploy.sh --with-gate` runs in it, and the same value is the one the deploy report speaks in (ADR-0110 D3, ADR-0134). **Unset means this machine has no candidate at all** — there is nothing to promote, rather than a promotion that is switched off (ADR-0110 D3). |

## Rules that span two keys

Each is reported at the key that broke it, and each mentions when the other value is a built-in default rather than
one the file wrote:

- `data_root` and `projects_root` must be absolute and must not be equal, nested, or one a parent of the other. A `..`
  is folded before they are compared.
- Every list refuses a duplicate.
- `owner` must be non-empty and contain no whitespace (it is a login name).
- Three limits refuse `0` by name, because Docker reads `0` as *unlimited*: `container_cpus`, `container_memory_mb`,
  `container_pids`. The three keys where `0` genuinely means *off* are `idle_stop_min`, `min_free_gb` and
  `session_disk_soft_gb`.

## Two worked examples

A single machine that a browser reaches over HTTPS through a TLS terminator you run yourself (Caddy, nginx) — this
is the shape a Headscale tailnet needs, since Headscale issues no node certificates:

```toml
role = "server"
machine_name = "laptop"
control_listen = "127.0.0.1:8080"
control_origin = "https://holosmith.example.net"
allowed_hosts = ["holosmith.example.net"]
owner = "adamolsson"
data_root = "/home/you/.local/share/holosmith/data"
projects_root = "/home/you/.local/share/holosmith/projects"
min_free_gb = 60
session_disk_soft_gb = 20

[egress]
allow = ["github.com"]

[linear]
mcp = "readonly"
```

The two disk numbers are different guards, and the arithmetic between them is the reason both are written out.
`session_disk_soft_gb` is one session's own ceiling — 20 is the default, and it is what a Rust session's build
needs, because a full test run followed by both musl release builds measured 9.6 GB of `target/` (ADR-0107) — while
`min_free_gb` is a whole-disk floor that refuses a create or a resume below it. The cap is per session and
`max_live_sessions` defaults to 3, so three Rust projects building at once hold up to 60 GB of worktrees, `target/`
and `node_modules/` between them: a host that lets them is the host that sets the floor near that sum, as this one
does, and a host whose disk is smaller is a host that lowers `max_live_sessions` rather than either number here. The
allow-list carries no registry host because the crates and the web app's packages are in a project's image and a build
needs no network (ADR-0106); a project that adds a dependency adds `crates.io`, `index.crates.io`, `static.crates.io`
and `registry.npmjs.org` back (see `docs/egress.md`).

**Neither disk number watches an image.** Image bytes live in the Docker daemon's storage rather than under the data
root, and with `docker_host` pointing at another machine they are not on this machine at all: `min_free_gb` measures the
data root and `session_disk_soft_gb` measures one worktree, so an image that filled the daemon's disk would be invisible
to both. Nothing in Holosmith watches them and no key here does — `docker system df` is the read, and `docker image
prune` is the repair. What the image path does bound is **how many builds run at once**: one per machine, under
`<data>/images/locks`, so a machine cannot be made to write several images' worth of layers at the same moment.

A pair: an always-on hub and one server behind it. The hub's registry names the server; the server trusts the hub by
node name.

```toml
# hub
role = "hub"
machine_name = "hub"
control_origin = "https://hub.example.net"
allowed_hosts = ["hub.example.net"]
owner = "adamolsson"
```

```toml
# server
role = "server"
machine_name = "laptop"
control_origin = "https://laptop.example.net"
allowed_hosts = ["laptop.example.net"]
allowed_hubs = ["hub"]
```

## What a deploy writes, and what it does not

`scripts/deploy.sh`'s tree phase renders this file from the config **the binary it installs loaded** (`config show`,
three lines changed) and rewrites it when that rendering differs, so hand edits survive a re-run. A file with a problem in it is a refusal **before** any step runs, never a
silent fallback; only a missing file at the default path means the built-in defaults are used and written.
`secrets/keys.toml` is treated differently from everything else on purpose: it is created when absent and never
written over, because it holds provider keys a deploy has no business reading, let alone rewriting.

The order that works on a fresh machine: run `scripts/deploy.sh --dry-run`, run the deploy, edit the config (the
deploy's own defaults are `localhost` origins and an empty allow-list), then run the deploy again — the second run is a
repair, and it is the whole of the recovery. Everything else about the install path is in `AGENTS.md`.

## Keys that are gone

A key this file used to document and no longer does is refused, not ignored: the walk reports it by name —
`config.toml:1:1: agent_toolchains: unknown key`, then `1 problem in config.toml` — and every command that loads a
config treats a problem as fatal, `serve` included. The rows are here so that searching for a name an older machine
still carries finds the answer.

| Gone | What to write instead |
|---|---|
| `agent_toolchains` | Nothing. A recipe's package set is fixed, and a session has no network unless its operator gives it one, so a package a project needs goes in that project's own `docker/Dockerfile`: its sessions then run `hs-<project>:<digest>`, built from that file over the project root (ADR-0123). A project that vendors a lock file into its image **checks that image itself**: the digest the recipe writes beside its crates is compared with the tree's lock by a script in the project's own CI, and this repository's `docker/Dockerfile` plus `scripts/check-crate-set.sh` are the pair to copy — Holosmith checks no project's crate set (ADR-0127). A project with no recipe runs `base_image`, which has no compiler. This project's own recipe carries `python3` — which the gate's `command -v python3` guards measure with, so an image without it would turn those cases into `SKIP`s — and `ripgrep` beside it. |
| `max_session_tokens` | Nothing: the ceiling it set has no source. It compared a session's spend with a number, and that number was a tally of the `usage` each `message.end` carried — a key that retired with the transcript's records, so nothing adds to the columns any more and a configured bound could never fire (ADR-0146). pi counts its own tokens and draws them in the terminal, which is where an operator reads them; what bounds a session that prints nothing is `idle_stop_min` (ADR-0141). `budget_exceeded` survives as one more `status_reason` word a climb may carry. |
| `turn_timeout_min` | Nothing: the deadline it set has no subject. A session's container runs pi on a pty, and a pty does not say when a program finished a piece of work, so a served session has no turn for a deadline to bound. What bounds a session that prints nothing is `idle_stop_min`, which reads when the terminal last produced output (ADR-0141). `turn_timeout` survives as one more `status_reason` word a climb may carry. |
| `abort_grace` | Nothing: the wait it bounded has no subject. It was the span an aborted turn's process got before the abort ladder's second rung, and the ladder retired with the turn it cancelled (ADR-0147). Ctrl-C in a terminal is what ends what the agent is doing, and a delete no longer waits for a turn. |
| `history_window` | Nothing: the window it set counted messages. A replay now carries a session's whole log — a `session.status` per transition and an `error` per policy — so there is no cut to compute, no `history.truncated` frame and no history route (ADR-0147). |
| `preview_listen` | Nothing: there is no second listener. It named the port a session's dev server was published on, under a second origin at `/<host>/<id>/*`; that listener, its route and the hub's hop through it are deleted, so a machine's surface is the control listener and its one origin (ADR-0151). A session's own process still listens on whatever port it chooses inside its container, and nothing in Holosmith publishes it. |
| `preview_origin` | Nothing: the origin belonged to the listener above, and `/api/health` no longer carries it either. A machine has one origin — `control_origin` — which is the address a browser reaches the API and the app on (ADR-0151). |
| `preview_upstream_port` | Nothing: the port it named was the one the deleted listener dialled inside a session's container. The container is no longer told a port (`HS_PREVIEW_PORT` is gone with it), so an agent's dev server binds whatever it would bind without Holosmith (ADR-0151). |
| `agent_image` | The same value under the name `base_image`: the image Holosmith owns and projects extend, defaulting to `holosmith-base:<version>`, which is what a deploy's images phase builds and what a session runs when its project has no recipe (ADR-0117, ADR-0123). A project that needs more writes `<project root>/docker/Dockerfile` instead, and its sessions run `hs-<project>:<digest>` (ADR-0126). |

**A removed name is deleted rather than renamed, and the order is part of it.** Each release refuses the other's
spelling, so no file that names either one loads in both: renaming a key before promoting writes a file the **running**
release can no longer start, and leaving the old name in writes one the new release refuses. What a promotion needs is a
file **both** releases load, so take the gone name out and leave the new one out too — each release then applies its own
default, the promotion's tree phase writes the new release's whole table afterwards, and the value is written back once
the machine serves the release that knows the name.

A promotion asks the question **before** the machine is touched: an upgrade has the release `current` names load the file
with its own binary (`config validate`) at the preflight, and refuses there — naming that release, the release this run
installs, the file and the key — before the smoke run, the drain and the first write. And if a promotion fails after the
tree phase, `scripts/deploy.sh` puts the file it found back before it restarts the release it switches back to, so a
revert never starts a release on a file a newer release rendered (ADR-0184). Two endings that order does not cover: a
restart the manager itself refuses stops the run with `current` and this file both the candidate's — a pair that agrees,
and the journal names why — and a `serve` started by hand on a file its own release refuses is a boot that fails rather
than a deploy, because the walk is fatal in every command that loads a config.

## Where the reasons are

The design notes behind these keys are in `docs/adr/`: ADR-0006 (one typed config, defaults < file < CLI), ADR-0010
(the four browser-facing checks), ADR-0044 and ADR-0054 (the preflight), ADR-0073 (the registry and its seed),
ADR-0075 (machine trust), ADR-0084 (the release tree), ADR-0155 (the delegation extension in the base image and the
two `[agent]` deadlines it reads), ADR-0157 (`[linear] mcp` as the MCP proxy's join, and the `linear` finding that says
when a configured machine has no key to spend).
