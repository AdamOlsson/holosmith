# Configuring Holosmith

One TOML file per machine, `/var/lib/holosmith/config.toml`, read by the controller, broker, proxies, the fixed
`dictation` service and the cli Compose service. The fixed layout is `/var/lib/holosmith`, with `data/` and `projects/`
beneath it; Compose mounts it at the same absolute path into `controller`, `broker`, `cli` and `tls-proxy` because the
broker passes session paths to the host Docker daemon and `tls-proxy` writes its state under the configurable
`data_root`. The four session proxies (`key-proxy` and `mcp-proxy` also `data/secrets`) and `tls-proxy` mount
`config.toml` read-only, `tls-proxy` mounts the root read-write, the fixed `dictation` service mounts `config.toml` and
`/var/lib/holosmith/data/dictation` read-only with `create_host_path: false`, and `workspace` mounts the checkout and
the Docker socket; `broker` and `cli` also mount the host `/dev` tree read-only (ADR-0218). `.env` carries the required
`HOLOSMITH_UID`/`HOLOSMITH_GID` for every stack and the optional `HOLOSMITH_VIDEO_GID`/`HOLOSMITH_RENDER_GID` read only
by the GPU overlays (`compose.vulkan.yaml`/`compose.rocm.yaml`). A missing file at the default path means the built-in
defaults for a local run; the Compose stack binds the file read-only with `create_host_path: false`, so the operator
creates it before `docker compose up -d --build`.

This is the **machine's** file. A project has a file of its own with the same name — `holosmith.toml` in the project's
repository, which names its image recipe — and that one is [project-file.md](project-file.md)'s subject, not this
page's (ADR-0189).

```bash
docker compose --profile cli run --rm cli holosmith config show       # resolved config, defaults and all, as TOML
docker compose --profile cli run --rm cli holosmith config validate   # every problem in the file, at once
docker compose --profile cli run --rm cli holosmith config get data_root
```

Edit `/var/lib/holosmith/config.toml` on the host and run `config validate` through the cli service: the deployed
stack binds `config.toml` read-only, so `config edit` inside the cli container cannot write it (and the cli image
carries no editor). A command after a config edit needs the service that read the file restarted or recreated:
`docker compose restart controller` for listener, backend or `[linear] mcp` settings, and
`docker compose restart egress-proxy` (and the other proxies) when their relevant sections changed. A
`control_origin`, `control_listen` or `data_root` edit that the TLS proxy reads also needs `docker compose restart tls-proxy`.
An `enabled` or `gpu` edit under `[dictation]` needs `docker compose restart controller dictation` — the controller
snapshots `enabled` and `gpu` at startup and the service reads its config once — while a `language`-only edit needs
only `docker compose restart dictation`.

Overrides are `--config PATH` for every command, `--port` and `--data-dir` for the controller, and `--admin-dir` for
the drain socket directory. The built-in defaults, the file, and then the override apply in that order; `--port` moves
the control listener **and** the control origin's port together, and `--data-dir` replaces the data root. Nothing else
is a flag (ADR-0006).

Three rules hold for the whole file:

- **An unknown key is a problem**, never ignored — a typo must not silently fall back to a default.
- **Every problem is reported at once**, each as `path:line:column: key: message`, so one run of `config validate`
  is one pass at the file.
- **Unset optionals are printed as comments** (`# owner unset`), never omitted: a key that disappears reads as a
  fallback, and `config show` output re-reads as the same value.

The sections below are the keys by what they decide. Types are TOML types; *duration* means a string with a unit —
`"1500ms"`, `"10s"`, `"2m"` — because a bare number does not say which unit it means.

## Backend

| Key | Type | Default | Meaning |
|---|---|---|---|
| `backend` | string | `"docker"` | `docker` or `stub`. What the controller runs unless `--backend` names another for this run. The `docker` mode asks `holosmith-broker` over its Unix socket for every session, network, proxy and terminal operation; the broker is the only service that holds the Docker socket. `stub` provisions nothing outside the process, so it needs no daemon and no repository. |

## Where it listens, and what it answers to

| Key | Type | Default | Meaning |
|---|---|---|---|
| `control_listen` | address | `"127.0.0.1:8080"` | The control listener: API, event streams, embedded app. Any `host:port`; port `0` asks the kernel. The **TLS proxy** forwards to this address and requires a loopback address on a fixed (non-zero) port, refusing any other `control_listen`. |
| `control_origin` | origin | `"http://localhost:8080"` | The origin a browser reaches the control listener on. Every request that changes something must carry one of them as its `Origin`, and it is the origin the app is told to use. `http(s)://host[:port]`, no path, query or fragment. When the host is one of the loopback names (`localhost`, `127.0.0.1`, `[::1]`), the other two are accepted as well, so a bookmark by IP works; any other host is that one origin and nothing else. The `Host` allow-list is a separate rule: `[::1]` must also be listed in `allowed_hosts` before a request carrying that `Host` is answered. `tls-proxy` requires an `https://` origin with a valid non-zero port and derives its one Caddy site host and listening port from this value; there is no second hostname or port key. Use an unprivileged port such as 8080: `tls-proxy` holds no capabilities. |
| `allowed_hosts` | string array | `[]` | The `Host` values this machine answers. Each is a bare name (`letters`, digits, `.`, `-`, `_`) or a bracketed IPv6 literal — no scheme, no path, no port. `localhost` and `127.0.0.1` are always allowed, so a default build serves its own app out of the box; `[::1]` is not, and a machine that wants it lists it. Duplicates are refused. It remains independent of `tls-proxy`'s hostname derived from `control_origin`, so the tailnet name belongs in both. |
| `owner` | string | unset | The tailnet login requests must come from. When set, a request carrying a `Tailscale-User-Login` header must match it exactly, and two values for that header are refused. A request with no such header — direct access, or through `tls-proxy`, which injects no login header — passes, so this is a check on the proxy in front, not an alternative to tailnet ACLs. |
| `machine_name` | string | `"local"` | What this machine calls itself: `/api/health`'s `machine_name` only, drawn by no row (ADR-0219 D2). Lowercase letters, digits and `-`, at most 63 characters. `local` is the reserved word for *the machine whose page this is*; a multi-machine deployment no longer exists, so there is no forwarding path or registry key to match. |

The four browser-facing checks — `bad_host`, `bad_origin`, `bad_client`, `bad_owner` — are decided by these keys and
applied to every route but the health probe.

## Where its files live

| Key | Type | Default | Meaning |
|---|---|---|---|
| `data_root` | path | `"/var/lib/holosmith/data"` | The data root: `app.db` and its WAL, session directories, `secrets/`, image build logs, archives, the update report/state/log under `update/`, the operator-provided dictation model under `dictation/model.bin`, the broker's staged session helper at `bin/holosmith`, the host-owned machine build cache under `cache/buildkit`, and the **TLS proxy**'s Caddy state under `tls/` (internal CA, certificates and private keys, 0700 directories and 0600 files) with the exposed **TLS root** `tls/root.crt` symlink. Absolute, and must not be equal to or inside `projects_root`. The Compose `dictation` service mounts the fixed layout `/var/lib/holosmith/data/dictation` read-only; a relocated `data_root` needs a matching Compose mount edit. |
| `projects_root` | path | `"/var/lib/holosmith/projects"` | The projects root. Each project is a **repository directory directly inside it** (`<projects_root>/<project>` with a `.git` directory), and session worktrees are made under `<projects_root>/.worktrees/<id>`. Absolute, and must not be equal to, inside, or a parent of `data_root` — deleting data must never touch a repository. |
| `docker_host` | string | unset | The daemon `docker -H` talks to: `unix://…`, `tcp://…` or `ssh://…`. Read by the broker and the cli service; the controller reaches the daemon only through the broker socket at `<data_root>/run/broker.sock`. Unset means the client's own default (`DOCKER_HOST`, else `unix:///var/run/docker.sock`). |

`/var/lib/holosmith/data/secrets/keys.toml` (mode 0600) is **not** a config key: `holosmith key set <id>` owns it, and
`key list` never prints a value. It has three tables. `[providers]` holds the model-provider keys the key proxy swaps
in, `[sessions]` the dummy key each live session spends, and `[tools]` holds one key per tool host — `linear` is the
one this build knows, so `key set linear` stores it, `holosmith proxy mcp` spends it, and `key revoke linear` forgets
it. A tool is not a provider: it has no model row and nothing in `models.json` names it. The key and MCP proxy Compose
services mount the secrets **directory** read-only as `HOLOSMITH_UID:HOLOSMITH_GID`, because the file is written by
rename and a file mount would pin the old inode (ADR-0050).

## What a session's container is

| Key | Type | Default | Meaning |
|---|---|---|---|
| `base_image` | string | `holosmith-base:<version>` | The image Holosmith owns and projects extend: what a session runs **when its project carries no recipe of its own**, the base a project's own recipe builds on, and what `holosmith image build --base` builds. Non-empty. **A session has no general Internet access, so what it can run is exactly what its image installed and cached at build time** — an image build has internet and a session does not, while a Sysbox session's inner daemon can still fetch pinned sources through the fixed `pinned-proxy` Compose service — which is why a toolchain a project needs goes in that project's image rather than in a key. A project whose own [project file](project-file.md) names a recipe — `docker/Dockerfile` unless it says otherwise — runs `hs-<project>:<digest>` instead, where the digest covers the recipe's bytes and this key's tag; Holosmith reads that recipe, names that tag, says in `doctor --quick` whether the image is built, and **builds it on the first session that needs it** — the base first, the project's tag after, one build at a time per machine, with the whole log under `<data>/images` and the failure's tail on the row (ADR-0123, ADR-0124). `holosmith image build <project>` is that build on its own, and `holosmith image build --base` pre-warms this image so a fresh machine does not pay for it inside somebody's first turn. The default is the generic image at this binary's version, which carries pi, the delegation extension (`pi-subagents`), git, node, certificates, pinned `fd-find` (with an `fd` symlink) and pinned `ripgrep` so pi's `find` and `grep` tools work offline, and **no compiler**. Point it at an image built by hand — `pi-agent:local`, or one you built and tagged yourself — and `doctor --full` reports the label difference (`docs/gate.md`). The pinned builds of that image and the project recipes come from `compose.yaml`'s `x-build-args`, the one tracked pin source (ADR-0201). |
| `container_cpus` | integer | `2` | Whole CPUs per session container. Docker reads `0` as unlimited, so the floor is 1. |
| `container_memory_mb` | integer | `4096` | MiB of memory per session container. At least 1. |
| `container_pids` | integer | `512` | Process count per session container. At least 1. |

The root `Dockerfile` builds ten targets — eight service images built by default (`controller`, `broker`, `proxy`, `tls`,
`cli`, `workspace`, `updater`, `dictation`) and the two GPU overlay targets (`dictation-vulkan`, `dictation-rocm`, the
ROCm target from the pinned ROCm base image in `compose.yaml`'s `x-build-args`; whisper.cpp requires HIP >= 6.1) — directly;
the base and project images remain lazily built by the broker, not Compose services. `holosmith image build
--base` and `holosmith image build <project>` are the lazy build verbs; there is no separate product build verb.

### Host runtimes and project devices

The machine's config owns the host runtime catalogue: `[runtimes]` maps a project's logical runtime name to a Docker
runtime. Device bindings are **not** a machine-config key: each project's own `holosmith.toml` carries a `[devices]`
table mapping its logical device names to host paths, optional group ids and optional project allow-lists (see
[project-file.md](project-file.md)). A machine file naming `[devices]` is refused as an unknown key. A project with no
runtime declaration gets the default runtime `runc`, which maps to Docker's own `runc` runtime and needs no `[runtimes]`
row.

```toml
[runtimes]
sysbox = "sysbox-runc"
```

| Key | Type | Default | Meaning |
|---|---|---|---|
| `[runtimes] <logical>` | string | `runc = "runc"` | A logical runtime name (lowercase letters, digits, `-`, `_`) mapped to a host Docker runtime name (letters, digits, `.`, `_`, `-`, starting with a letter or digit). The broker passes the host runtime to Docker as `--runtime`; a runtime the daemon does not offer is refused. A mapping to `sysbox-runc` selects the Sysbox session shape described below. The built-in default config writes only the `runc` row, so `sysbox = "sysbox-runc"` is an operator opt-in in `/var/lib/holosmith/config.toml` after installing Sysbox on the host, while this repository's own `holosmith.toml` requests `runtime = "sysbox"`. |

### Sysbox sessions and their inner Docker daemon

Mapping a logical runtime to `sysbox-runc` is how a project whose recipe installs Docker Engine gets a session that can
run nested containers. The host must already offer the Sysbox runtime to its Docker daemon (`docker info`'s runtime
list names `sysbox-runc`); `doctor --quick` reports a configured mapping that is missing or unavailable as information
and `doctor --full` reports it as a failure (ADR-0193). Holosmith neither installs Sysbox nor adds its mapping to the
config. Add `sysbox = "sysbox-runc"` under `[runtimes]` by hand when the runtime is installed and a project requests
`runtime = "sysbox"` (this repository's own project file does). A Sysbox session's recipe must install Docker Engine —
this repository's `docker/Dockerfile` does — and keep no `ENTRYPOINT`; a plain `runc` session needs neither that
recipe nor a daemon inside the container.

A Sysbox session keeps the same hardening as any other session — no `--privileged`, `--cap-drop ALL`,
`no-new-privileges`, the three limits and no host Docker socket — but its outer container starts as `--user 0:0` inside
Sysbox's user namespace so its `session-init` can start an inner `dockerd`. The inner daemon's data lives at
`<data_root>/sessions/<id>/docker`, is bound at `/var/lib/docker` only for that session, and its socket is local to the
container at `/var/run/docker.sock`; `session-init` waits for the socket, hands it to the host worktree uid, clears the
root process's supplementary groups and `exec`s the terminal helper as that uid. The session helper's `docker` wrapper on
`PATH` (`/usr/local/bin/docker`, the `docker-shim` subcommand) injects `--user <worktree uid>:<gid>` for `run`, `create`
and `exec` when the caller named neither `--user` nor `-u`, then execs `/usr/bin/docker` with the six session proxy
variables (`HTTP_PROXY`, `HTTPS_PROXY`, `http_proxy`, `https_proxy`, `NO_PROXY`, `no_proxy`) overridden on the CLI
child with the session's resolved pinned-proxy URL and no-proxy list, while the agent's own shell keeps its proxy
environment. Session delete and the startup reconcile remove this Docker storage through a trusted
broker-owned helper container, because the inner daemon
can leave host-root-owned files there that the host user cannot delete. Stop, merge and delete also return a worktree
whose entries the inner daemon left host-root-owned to the host worktree owner through a broker-owned `chown` helper
mounted only on that worktree.

The broker validates every create against the daemon's runtime list and the device paths from the project's own
`[devices]` table. An unmapped or unknown logical name, a host runtime the daemon does not offer, or a device
restricted to another project is a refusal naming the logical name and the mapping; `invalid_device`, `unknown_device`
and `device_not_allowed` remain hard refusals. An absent mapped device path (`device_absent`), or a Docker create
refusal of the device arguments, instead triggers **device fallback** on every provision: new create, resume, startup
recovery and update repair each try the full `[session] devices` set once and, on that failure, start the session
without any requested devices (all-or-nothing; no partial or subset attachment). A new user-initiated create records a
one-shot **device notice** naming the omitted logical devices in requested order and shown once on the session screen
until acknowledged; resume, startup recovery and update repair record none, and the sessions screen never shows it.
Companion devices do not fall back: a companion attachment failure still refuses the create.
Devices are attached when a container is created, so a **hotplugged device needs a resume or recreate** after it
appears; the resume or recreate retries the full set. The broker and `cli` mount the host `/dev` tree read-only
(ADR-0218), so a *host* device path outside `/dev` and outside Compose's existing mounts is reported absent — and now
falls back — while paths under Compose's existing mounts (such as `/var/lib/holosmith`) or in the image can still
exist. `doctor --quick` reports configured mappings and project requests with `runtime:` and `device:` lines as `info`
so an optional device or runtime cannot refuse a boot; `--full` reports those same cases as `fail`, unchanged by
fallback. `holosmith image run` stays the normal default `runc` shape: it does not apply a project's `[session]`
runtime or devices.

A Sysbox session's inner Docker daemon answers `docker info` on the container's local `/var/run/docker.sock`, so
`scripts/verify.sh` detects that working daemon and runs the daemon, network and image cases inside the session as the
full gate; a plain `runc` session has no daemon and reports the daemon-free half instead. The workspace Compose service,
`docker compose --profile workspace run --rm workspace scripts/verify.sh`, is the checkout/CI spelling that runs the
full gate with the workspace image's pinned toolchain. The session has no host Docker socket and no `ssh`. A project
whose sessions need nested containers installs Docker Engine in its own recipe (this repository's `docker/Dockerfile`
installs Docker CE, CLI, containerd, buildx and compose from Docker's pinned Debian repository with the `docker` shim),
keeps `pi` at the pin, and sets no `ENTRYPOINT` (the helper is the image's command; the launch passes `--user`).

An inner Docker daemon reaches pinned package and toolchain sources through the fixed **pinned-source proxy** Compose
service `pinned-proxy` (alias `pinned-proxy` on port 3129), which the broker attaches to every session's `--internal`
network; the proxy service is long-lived on `egress` and the broker never starts or replaces it. Its allow-list is fixed
in `pins/pinned-hosts.txt` (the Debian, Docker and Alpine mirrors, npm's registry, musl.cc, the Rust and crates hosts,
and the pinned OCI registry hosts) — there is no config key for it and a project file cannot add a host. Before
starting the inner `dockerd`, `session-init` writes the Docker CLI proxy config, the apt proxy config and the global
npm config, and gives `dockerd` the pinned proxy in its `HTTP_PROXY`/`HTTPS_PROXY`/`NO_PROXY`; every other destination
is refused, and the session network remains internal. The pinned proxy is attached on both arms of the Internet-access
checkbox, because pinned builds are not general Internet access.

A Sysbox session also mounts the host-owned machine build cache: the generic base scope's content at
`/var/cache/holosmith/buildkit/base` and its own project's scope at `/var/cache/holosmith/buildkit/project`, read-only,
and never another project's directory. Because BuildKit's local importer needs a writable `index.json.lock` next to
the cache content, the broker overlays one per-session writable lock file from
`<data>/sessions/<id>/build-cache-locks/{base,project}.lock`; the shared cache content is never written. `session-init`
exports `HOLOSMITH_BUILD_CACHE=/var/cache/holosmith/buildkit` for the product build path when a scope is mounted, and
the CLI reads that variable into its session settings while broker and host builds leave it unset. The session imports
a scope only when it carries a valid BuildKit `index.json`. Host builds import and export the matching scope under
`<data>/cache/buildkit` (ADR-0209).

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
| `agent.subagent_checkpoint_ms` | integer | `600000` | How long before `subagent_timeout_ms`'s deadline a delegated run is asked to checkpoint and stop: finish the current tool call, report what changed and what is unrun, and start no new work. Milliseconds, and the unit is in the key's name. |
| `agent.subagent_timeout_ms` | integer | `3600000` | The run-level deadline a delegated piece of work defaults to when the launch names none. Milliseconds, and the unit is in the key's name. |
| `agent.skill_dirs` | array of strings | `[]` | Absolute host directories mounted **read-write** into every session as Pi skill sources at `<pi-home>/resources/skills/<index>` and passed to Pi with `--skill`; a Retrospective run mounts them read-only. Paths must be clean absolute paths without `.`/`..`, and duplicates are refused. Adding or editing files inside a listed directory needs no rebuild or restart; changing the list needs `docker compose restart controller`. A missing source fails the session create through Docker `--mount`; `doctor` reports configured paths as unchecked unless they lie under `data_root` or `projects_root` (ADR-0215). |
| `agent.prompt_dirs` | array of strings | `[]` | Absolute host directories mounted **read-write** into every session as Pi prompt-template sources at `<pi-home>/resources/prompts/<index>` and passed to Pi with `--prompt-template`; a Retrospective run mounts them read-only. Same path, duplicate, restart and validation rules as `agent.skill_dirs`. |

The delegation extension (`pi-subagents`) is in the **base image**, so a project that extends the base has it, and a
session's launch line loads it with `-e` from the image's own global package directory: nothing is read from the pi
directory of the host account, and there is no per-session choice about it. **Whether an image carries it is
asked of the image**, once per image per process, before the launch (`docker run --rm --network none --entrypoint test
<image> -d /usr/local/lib/node_modules/pi-subagents`): a project's own recipe may be built from something else, and pi
given an `-e` for a path that is not there prints one error and exits instead of starting, so the two words are passed
only to an image that answers yes. The launch line records the answer — `(pi <version>, subagents present|absent)` —
and a probe that cannot run counts as absent, because a session without the tool beats a session that will not start.
What the agent directory holds instead is a rendering: these two values are written to
`<data>/sessions/<id>/pi-home/extensions/subagent/config.json` on **every** start, beside `models.json`, `mcp.json` and
`gitconfig`, in pi-subagents' own shape — `timeoutMs` and `checkpointBeforeDeadlineMs`, bare integers, plus the fixed
compact-result keys `artifactDir: "session"`, `inlineToolDisplay: "summary"` and `activeRunsPrompt: true`. The file is
written even on an image that carries no extension, where it is inert: it is this machine's values and not a
statement about the image, and the file's presence is what keeps the rendering out of a per-session question. A
Retrospective run gets the same rendering in its `/out/pi-home/extensions/subagent/config.json`.

The same start writes the product's pi instructions into the agent directory: `AGENTS.md` from `prompts/session.md`
and `APPEND_SYSTEM.md` from `prompts/APPEND_SYSTEM.md` (ADR-0204). `session.md` carries the container facts — host
resource paths and skill layout, the worker gate, scratch cleanup, lane worktrees and artifact separation — while the
global append carries the compact delegated-result envelope and review-handoff rules (ADR-0223). Skills and prompt
templates are not built in: they come from the machine's `agent.skill_dirs` and `agent.prompt_dirs` host directories,
mounted under `<pi-home>/resources/` and passed to Pi with the repeatable `--skill` and `--prompt-template` flags
(ADR-0215). The flags leave repository-local `.pi/skills` and `.pi/prompts` ahead on name collisions. A Retrospective
run gets the same directories read-only, the global append and the delegation config, and keeps its built-in
`prompts/retrospective.md` template.

The extension validates the file when it loads, and neither value is a switch: `checkpointBeforeDeadlineMs` must be a
positive integer no larger than 2147483647, and one that breaks a key it refuses fails the **extension's** load rather
than the session — pi prints the sentence and starts anyway, so what a bad value costs is the delegation tool for that
session. A `timeoutMs` the extension cannot use is ignored and the launch's own deadline applies.

## What a session may reach

| Key | Type | Default | Meaning |
|---|---|---|---|
| `network_default` | boolean | `false` | Whether a new session's "Internet access" checkbox starts checked. The create request still decides per session. |
| `egress.allow` | string array | `[]` | The domains the egress proxy lets a session reach, through `CONNECT` on 443. Lowercase bare domains: no scheme, port, path or wildcard; duplicates refused. Empty means a session has **no** Internet. |
| `linear.mcp` | string | `"off"` | Whether a session's agent is configured with Linear's MCP tools: `off` writes no MCP configuration at all, `readonly` points it at the read-only endpoint (its read tools, no create or update — the key's own permission in the workspace is the other half), and `write` uses the full endpoint. The file is written into the session's `pi-home` on every start and removed when the key says `off`; it names the MCP proxy and the session's dummy key, so it carries no credential (ADR-0100). **The same word is the MCP proxy's attach rule**, so `off` is also the one mode whose sessions cannot reach Linear at all (ADR-0157). The server it writes is named `holosmith-linear`, not `linear`, because pi lets a repository's own `.pi/mcp.json` replace a global entry of the same name and a session's file is the global scope: the machine's entry cannot be replaced by a repository's (ADR-0102). A mode set with no key stored answers every Linear call `503`, which `doctor --full`'s `linear` line reports. |

A session's network is `--internal`: the only ways out are the key proxy (provider calls, with a per-session dummy
key), the MCP proxy (a tool's host, with the same dummy), the pinned-source proxy (the fixed pinned hosts an inner
Docker daemon builds fetch from) and, when Internet access is on, the egress proxy for the allow-list. The key proxy
and the pinned-source proxy are attached either way, because a model call and a pinned build must work with the
checkbox off; the MCP proxy is attached by `[linear] mcp`, so a session whose agent is configured with Linear reaches
that one host through that one service whatever its row says about Internet access; the egress proxy is the
checkbox's alone (ADR-0099, ADR-0157, ADR-0199). Provider and tool keys never enter a container (ADR-0045, ADR-0048,
ADR-0098).

The `mcp.json` that `[linear] mcp` writes and the MCP proxy's attach are **one answer**: `off` writes no file and
leaves the proxy off the session's network, and `readonly`/`write` do both. That is why `off` writes no file rather
than a disabled entry, and why the file is rewritten on every start — a resume after `write → off` has to come back
with neither (ADR-0100, ADR-0157).

## When a session stops, and what it costs

| Key | Type | Default | Meaning |
|---|---|---|---|
| `max_live_sessions` | integer | `3` | How many sessions may be live at once (starting, idle or running). At least 1. A create **or a resume** at the cap evicts the least recently used **idle** session, or is refused `409 cap_reached` when nothing is idle (ADR-0024, ADR-0154). |
| `idle_stop_min` | integer | `30` | Minutes a session's terminal may be quiet before the sweeper stops it. **`0` is the off switch** (no sweeper). Minutes are whole, and the sweeper ticks every five seconds. Quiet is the **recorded terminal output**, not the row's age alone: a session whose terminal has produced a chunk inside the bound is left alone, and so is one with a terminal pane attached, because a session somebody is reading is never swept (ADR-0141). |
| `stopped_ttl_days` | integer | `7` | Days a `stopped` session is kept before the expiry sweep deletes it and its worktree. At least 1 (ADR-0070). |
| `min_free_gb` | integer | `20` | Free space, in whole GB, this machine must have on the data root. It is a **preflight** floor — the controller refuses to boot below it and `doctor` reports it — and the create and the resume answer `507 disk_floor`. `0` disables the floor. |
| `session_disk_soft_gb` | integer | `40` | A per-session soft cap on the worktree and inner Docker storage (`<data>/sessions/<id>/docker`) together. Past it the session is stopped with reason `disk_quota`. **`0` is the off switch** (no watchdog). The worktree's size includes `target/` and `node_modules/`, so a large project should raise this rather than rebuild on every resume (ADR-0069); the Docker directory is counted only when it exists (ADR-0197, ADR-0205), and its built storage is kept until the session is deleted (ADR-0195, ADR-0197, ADR-0205, ADR-0206). The default is 40 because offline builds made a session's full command set normal and a Sysbox session's inner Docker storage is counted beside its worktree: a BuildKit Sysbox full-gate session measured **9.39 GiB** of worktree plus **15.90 GiB** of inner Docker storage, **25.29 GiB** together (ADR-0206). ADR-0107 raised the default from 10 to 20 when one Rust session's `target/` alone measured **9.2 GB** after `cargo build --locked`, `cargo clippy --all-targets` and `cargo test --no-run`, and **9.6 GB** after both musl release builds; against the together total of 25.29 GiB, 20 would stop the session mid-gate, while 40 leaves 14.71 GiB of headroom for the next configuration or a second full gate. |
| `machine_build_cache_gb` | integer | `10` | The host-owned machine build cache's size cap, in whole GiB; **`0` switches the cache off**. Host builds import and export local BuildKit scopes under `<data>/cache/buildkit`: `base/` for the generic base image's layers and `projects/<project>/` for one project's recipe layers. A Sysbox session mounts `base/` and its own `projects/<project>/` content read-only at `/var/cache/holosmith/buildkit/base` and `/var/cache/holosmith/buildkit/project`, with a per-session writable `index.json.lock` overlaid, and imports only when that scope carries a valid BuildKit `index.json`; no session writes the shared cache, and the cache is host-owned and outside `session_disk_soft_gb`. Enforcement runs under the machine build lock after a successful host build (not after a skipped tag-exists build): project scopes whose project is no longer under `projects_root` are removed, then project scopes are evicted oldest last-used first until the cap is met, and the base scope is removed only if it alone exceeds the cap; stale cleanup is skipped when `projects_root` is missing or unreadable. The cache is best-effort and never fails a build: an unwritable scope gets no flags, and a cache lock/export/import failure retries once without cache flags while a recipe failure is not retried. A tag that already exists skips its build and does not refresh the cache, and `holosmith image build --force` rebuilds and repopulates an evicted scope. Classic-builder mode (`DOCKER_BUILDKIT=0`) omits the local-cache flags. The Compose service images built by `docker compose up --build` are outside this cache (ADR-0209). |
| `project_backup` | boolean | `false` | Take one verified backup bundle of the project per day (ADR-0034). |

## Git: what a merge and a publish touch

| Key | Type | Default | Meaning |
|---|---|---|---|
| `merge.targets` | string array | `["main", "master"]` | The branches a session's work may be merged into, written on the host. Each must be a plain branch name (no whitespace or control characters, no `..`, no `@{`, no leading `-`, none of `~^:?*[\`, no empty component, no component beginning with `.` or ending in `.lock`); duplicates refused. Naming a branch a repository does not have is not refused here — it surfaces at the merge. |
| `publish.remotes` | string array | `[]` | The remotes a session branch may be pushed to. Each is a remote name: letters, digits, `.`, `_`, `-`, not starting with `-`; duplicates refused. Empty **disables** publishing (ADR-0066). |

**The delete sheet does not read `[merge] targets`.** Its warning asks whether a session's commits are on an existing
local `main` or `master` — the two conventional mainline names — and falls back to the branch's ahead count when a
repository has neither, so a project whose mainline is another name still warns (ADR-0190). The key stays a merge's
policy: where a session's work *may* be landed.

All git work happens on the host: a session gets a worktree and an `agent/<id>` branch, and the controller merges,
diffs, snapshots and publishes. No container owns the repository.

## Dictation

| Key | Type | Default | Meaning |
|---|---|---|---|
| `dictation.enabled` | boolean | `false` | Whether the session screen offers dictation at all. When `true`, the fixed `dictation` service needs the operator-provided model at `<data_root>/dictation/model.bin` (directory `0700`, file `0600`, owned by the machine's data root owner); a missing or unreadable model is reported `info` by `doctor --quick` and `fail` by `doctor --full`. Disabled reports nothing about the model. |
| `dictation.language` | string | `"en"` | `"auto"` or a lowercase two-letter Whisper language code. Anything else is refused at the key: the worker fails closed on a code it does not know, so this is a spelling rule rather than a second language table. |
| `dictation.gpu` | string | `"off"` | `off` runs the CPU worker; `vulkan` or `rocm` requests the matching AMD-only GPU overlay (`compose.vulkan.yaml` or `compose.rocm.yaml`) and backend. There is no NVIDIA backend and no CPU fallback: a requested GPU backend that cannot start or load the model fails closed, and `doctor` and the stream status report a config/overlay/backend mismatch. |

The service reads its config at startup and the controller snapshots `enabled` and `gpu` at startup, so an `enabled`
or `gpu` change takes effect with `docker compose restart controller dictation`, while a `language`-only change needs
only `docker compose restart dictation`. The GPU choices are AMD-only overlays and there is no CPU fallback for a
requested GPU backend that cannot start or load the model. `doctor --quick` reports a missing or unreadable model as
`info` and `--full` as `fail`, and `--full` compares the controller's `GET /api/dictation` backend with `gpu` to report
a config/overlay/backend mismatch. The updater reads the same key and adds the matching overlay to `docker compose up`.
No other `[dictation]` keys exist. The model is an operator-provided file and is never baked into an image or
downloaded by the service; the optional `.env` `HOLOSMITH_VIDEO_GID`/`HOLOSMITH_RENDER_GID` are read only by the GPU
overlays (`/dev/dri` and `/dev/kfd` groups), while the base stack needs only `HOLOSMITH_UID`/`HOLOSMITH_GID`.
The Compose `dictation` service binds the fixed layout path `/var/lib/holosmith/data/dictation` read-only with
`create_host_path: false`, matching the machine's other fixed-layout mounts. `doctor` checks the configured path
`config.dictation_model_path()` (`<data_root>/dictation/model.bin`) on the host, and the service resolves that same
configured path inside its container; a relocated `data_root` therefore requires a matching Compose mount edit so the
model is visible inside the container.

## Rules that span two keys

Each is reported at the key that broke it, and each mentions when the other value is a built-in default rather than
one the file wrote:

- `data_root` and `projects_root` must be absolute and must not be equal, nested, or one a parent of the other. A `..`
  is folded before they are compared.
- Every list refuses a duplicate.
- `owner` must be non-empty and contain no whitespace (it is a login name).
- Three limits refuse `0` by name, because Docker reads `0` as *unlimited*: `container_cpus`, `container_memory_mb`,
  `container_pids`. The four keys where `0` genuinely means *off* are `idle_stop_min`, `min_free_gb`,
  `session_disk_soft_gb` and `machine_build_cache_gb`.

## A worked example

A single machine that a browser reaches over HTTPS through the built-in **TLS proxy** (`tls-proxy`) on its tailnet
(Tailscale or Headscale) — the one supported external listener; it serves the port named by `control_origin` on
`tailscale0`'s IPv4 address with Caddy's internal CA and no capabilities (an unprivileged port such as 8080) and
forwards to the loopback controller:

```toml
machine_name = "laptop"
control_listen = "127.0.0.1:8080"
control_origin = "https://holosmith.example.net:8080"
allowed_hosts = ["holosmith.example.net"]
data_root = "/var/lib/holosmith/data"
projects_root = "/var/lib/holosmith/projects"
min_free_gb = 120
session_disk_soft_gb = 40
machine_build_cache_gb = 10

[egress]
allow = ["github.com"]

[linear]
mcp = "readonly"
```

Install the **TLS root** (`<data_root>/tls/root.crt`) once as a CA on each phone or laptop that uses the TLS proxy; the private key
stays in `<data_root>/tls` and is never copied off the host. Automatic certificate renewal reuses the same root, and
moving the whole data root preserves it; deleting the data root creates a new root to install again. See
[remote access](remote-access.md) for the tailnet prerequisites and Headscale note.

The disk numbers are different guards, and the arithmetic between them is the reason all three are written out.
`session_disk_soft_gb` is one session's own ceiling — 40 is the default, and it is what a session's normal command
set needs, because a BuildKit Sysbox full-gate session measured 25.29 GiB over the worktree and its inner Docker
storage together (ADR-0206), and the worktree's `target/` alone measured 9.6 GB after a full test run followed by
both musl release builds (ADR-0107) — while `min_free_gb` is a whole-disk floor that refuses a create or a resume
below it. The cap is per session and `max_live_sessions` defaults to 3, so three sessions building at once hold up
to `3 × 40 = 120 GB` of worktrees, `target/`, `node_modules/` and inner Docker storage between them: a host that
lets them is the host that sets the floor near that sum, as this one does, and a host whose disk is smaller is a
host that lowers `max_live_sessions` rather than any number here. `machine_build_cache_gb` bounds the shared,
host-owned cache under the data root separately: it is outside every session's `session_disk_soft_gb`, and a
session only reads it through its read-only mounts. The
allow-list carries no registry host because the crates and the web app's packages are in a project's image and an
image build needs no general network (ADR-0106); a Sysbox session's inner daemon still reaches its fixed pinned sources
through the fixed `pinned-proxy` service, and a project that adds an unpinned dependency adds `crates.io`,
`index.crates.io`, `static.crates.io` and `registry.npmjs.org` back (see [egress](egress.md)).

**No disk number watches a host image.** Product and project image bytes live in the Docker daemon's storage
rather than under the data root, and with `docker_host` pointing at another machine they are not on this machine at
all: `min_free_gb` measures the data root, `session_disk_soft_gb` measures one session's worktree plus its inner
Docker storage (`<data>/sessions/<id>/docker`), and `machine_build_cache_gb` bounds only the host-owned machine build
cache under `<data>/cache/buildkit`, so a host image that filled the daemon's disk would be invisible to all three.
Nothing in Holosmith watches host images and no key here does — `docker system df` is the read, and `docker image
prune` is the repair. What the image path does bound is **how many builds run at once**: one per machine, under
`<data>/images/locks`, so a machine cannot be made to write several images' worth of layers at the same moment. The
machine build cache is bounded and cleaned as described at `machine_build_cache_gb`: host builds import and export
their matching scope, stale project scopes are removed, oldest project scopes are evicted first, and the base scope
is removed only when it alone exceeds the cap.

This repository's own project requests the Sysbox runtime, so its machine adds the operator-installed mapping and
keeps the built-in `runc` row:

```toml
[runtimes]
runc = "runc"
sysbox = "sysbox-runc"
```

## Compose layout, bootstrap and data

The stack mounts `/var/lib/holosmith` at the same absolute path into `controller`, `broker`, `cli` and `tls-proxy`, and
mounts `config.toml` read-only inside it with `create_host_path: false`. The four session proxies mount only
`config.toml` read-only (plus `data/secrets` for `key-proxy` and `mcp-proxy`); `tls-proxy` also mounts the root
read-write for its `<data_root>/tls` state, the fixed `dictation` service mounts `config.toml` and
`/var/lib/holosmith/data/dictation` read-only with `create_host_path: false`, and `workspace` mounts the checkout and
the Docker socket; `broker` and `cli` also mount the host `/dev` tree read-only (ADR-0218). Every deployment command
runs from the deployment checkout's project root; Compose passes `${PWD}` as `HOLOSMITH_DEPLOYMENT_ROOT` and `${HOME}`
to the broker, and mounts the deployment checkout read-only at `/deployment` for validation. `.env` carries
`HOLOSMITH_UID` and `HOLOSMITH_GID` for every stack, plus the optional `HOLOSMITH_VIDEO_GID` and `HOLOSMITH_RENDER_GID`
used only by the GPU overlays (`compose.vulkan.yaml` and `compose.rocm.yaml`).

The operator creates the fixed layout before `docker compose up -d --build`, owned by `HOLOSMITH_UID:HOLOSMITH_GID`:
`/var/lib/holosmith`, `/var/lib/holosmith/projects`, `/var/lib/holosmith/data`,
`/var/lib/holosmith/data/secrets` (0700), `/var/lib/holosmith/data/dictation` (0700), and
`/var/lib/holosmith/config.toml` (0644). The operator installs the Whisper model as
`/var/lib/holosmith/data/dictation/model.bin` (0600) when dictation is enabled; the directory must exist before the
stack starts even when dictation is disabled, because the mount refuses a missing host path. A relocated `data_root`
requires editing the `dictation` service's Compose mount to bind `<data_root>/dictation` at the same in-container path
the service reads, or the service and `doctor` will look at different paths. The operator ensures
`~/.gitconfig` exists too: Compose mounts `${HOME}/.gitconfig`, `${HOME}/.ssh` and `${HOME}/.config/git` read-only
with `create_host_path: false` for the file. `keys.toml` (0600) is created by `holosmith key set` through the cli
service; the key and MCP proxies mount `/var/lib/holosmith/data/secrets` read-only as that owner, so the directory
must exist before the stack starts and must never be a missing file mount.

There is no deploy script, release tree or install mode, and no Holosmith systemd unit. Updating is replacing the
stack from the deployment checkout's local `master`: `docker compose up -d --build` rebuilds the service images and
starts them, or the app's **Update** sheet asks the broker to launch the ephemeral `holosmith-updater` container,
which archives local `master` (ignoring uncommitted changes), reads `[dictation] gpu` from the fixed
`/var/lib/holosmith/config.toml` (mounted read-only into the ephemeral container) to add `compose.vulkan.yaml` or
`compose.rocm.yaml` when needed, builds the updater image then the stack, waits for healthy controller and broker,
records the deployed commit under `data/update/deployment.json`, and rebuilds the recorded previous commit on failure
with the same overlay. Running sessions are dropped, and no drain is performed. No `[update]` config key is read. Data
persists under `/var/lib/holosmith` until the operator deletes it. The
database is created from one embedded schema (`crates/holosmith-controller/schema.sql`, `SCHEMA_VERSION = 12`): a
missing or empty database creates the schema and records the version; a database recording another version refuses
with:

```text
the database at <database path> records schema <recorded>, and this build uses schema 12: this build does not migrate old databases — delete and recreate the data directory <data directory>
```

Holosmith never automatically deletes a mismatched database; the operator deletes and recreates the data directory
explicitly (which also removes `data/secrets` and the dictation model under `data/dictation`, so recreate
`secrets` and `dictation` (mode 0700), install the model again, and run `key set` again).

## Keys that are gone

A key this file used to document and no longer does is refused, not ignored: the walk reports it by name —
`config.toml:1:1: agent_toolchains: unknown key`, then `1 problem in config.toml` — and every command that loads a
config treats a problem as fatal, the controller included. The rows are here so that searching for a name an older
machine still carries finds the answer.

| Gone | What to write instead |
|---|---|
| `role` | Nothing; every machine runs the one single-machine Compose stack (ADR-0201). |
| `[update] enabled`, `[update] repository`, `[update] public_key`, `[update] source` | Nothing; the signed release manifest, pinned signing key and candidate flow are removed (ADR-0198, ADR-0201). The updater builds the deployment checkout's local `master` and reads no update config (ADR-0212). |
| `keep_releases` | Nothing; there is no release tree (ADR-0201). |
| the host-registry seed path and peer allow-list keys | Nothing; the host registry and hub forwarding are removed (ADR-0201). |
| the session and network name prefix keys | Nothing; service, container and network names are fixed (ADR-0201). |
| `agent_toolchains` | Nothing. A recipe's package set is fixed, and a session has no general Internet unless its operator gives it one (a Sysbox session's inner daemon reaches only the fixed pinned sources through the fixed `pinned-proxy` service), so a package a project needs goes in that project's own `docker/Dockerfile`: its sessions then run `hs-<project>:<digest>`, built from that file over the project root (ADR-0123). A project that vendors a lock file into its image **checks that image itself**: the digest the recipe writes beside its crates is compared with the tree's lock by a script in the project's own CI, and this repository's `docker/Dockerfile` plus `scripts/check-crate-set.sh` are the pair to copy — Holosmith checks no project's crate set (ADR-0127). A project with no recipe runs `base_image`, which has no compiler. This project's own recipe carries `python3` — which the gate's `command -v python3` guards measure with, so an image without it would turn those cases into `SKIP`s — and inherits `fd-find` and `ripgrep` from the base image rather than repeating them. |
| `max_session_tokens` | Nothing: the ceiling it set has no source. It compared a session's spend with a number, and that number was a tally of the `usage` each `message.end` carried — a key that retired with the transcript's records, so nothing adds to the columns any more and a configured bound could never fire (ADR-0146). pi counts its own tokens and draws them in the terminal, which is where an operator reads them; what bounds a session that prints nothing is `idle_stop_min` (ADR-0141). `budget_exceeded` survives as one more `status_reason` word a climb may carry. |
| `turn_timeout_min` | Nothing: the deadline it set has no subject. A session's container runs pi on a pty, and a pty does not say when a program finished a piece of work, so a session has no turn for a deadline to bound. What bounds a session that prints nothing is `idle_stop_min`, which reads when the terminal last produced output (ADR-0141). `turn_timeout` survives as one more `status_reason` word a climb may carry. |
| `abort_grace` | Nothing: the wait it bounded has no subject. It was the span an aborted turn's process got before the abort ladder's second rung, and the ladder retired with the turn it cancelled (ADR-0147). Ctrl-C in a terminal is what ends what the agent is doing, and a delete no longer waits for a turn. |
| `history_window` | Nothing: the window it set counted messages. A replay now carries a session's whole log — a `session.status` per transition and an `error` per policy — so there is no cut to compute, no `history.truncated` frame and no history route (ADR-0147). |
| `preview_listen` | Nothing: there is no second listener. It named the port a session's dev server was published on, under a second origin at `/<host>/<id>/*`; that listener, its route and its forwarding hop are deleted, so a machine's surface is the control listener and its one origin (ADR-0151). A session's own process still listens on whatever port it chooses inside its container, and nothing in Holosmith publishes it. |
| `preview_origin` | Nothing: the origin belonged to the listener above, and `/api/health` no longer carries it either. A machine has one origin — `control_origin` — which is the address a browser reaches the API and the app on (ADR-0151). |
| `preview_upstream_port` | Nothing: the port it named was the one the deleted listener dialled inside a session's container. The container is no longer told a port (`HS_PREVIEW_PORT` is gone with it), so an agent's dev server binds whatever it would bind without Holosmith (ADR-0151). |
| `agent_image` | The same value under the name `base_image`: the image Holosmith owns and projects extend, defaulting to `holosmith-base:<version>`, which `holosmith image build --base` builds and what a session runs when its project has no recipe (ADR-0117, ADR-0123). A project that needs more writes `<project root>/docker/Dockerfile` instead, and its sessions run `hs-<project>:<digest>` (ADR-0126). |

A removed name is deleted rather than renamed: this build refuses a file naming a key it does not know, and there is
no promotion or restore path to keep an old spelling loadable.

## Where the reasons are

The design notes behind these keys are in `docs/adr/`: ADR-0006 (one typed config, defaults < file < CLI), ADR-0010 (the
four browser-facing checks), ADR-0044 and ADR-0054 (the preflight), ADR-0155 (the delegation extension in the base image
and the two `[agent]` deadlines it reads), ADR-0157 (`[linear] mcp` as the MCP proxy's attach rule, and the `linear`
finding that says when a configured machine has no key to spend), ADR-0193 (the `[runtimes]` catalogue and the broker's
logical capability resolution), ADR-0216 (project-owned `[devices]` bindings moved from the machine config), ADR-0218
(the broker and cli see the host `/dev` tree read-only), ADR-0225 (device fallback and the device notice), ADR-0201
(the single-machine Compose stack and its fixed layout), ADR-0202 (the single embedded schema and mismatch refusal),
ADR-0213 (the TLS proxy as the one external listener) and ADR-0214 (dictation as a fixed local service with a terminal
bar, AMD-only GPU overlays, server-side sanitization and no transcript persistence).

## Running the stack by hand, and the traps in it

The stack is `docker compose up -d --build` from a checkout, and the operator commands run through `docker compose
--profile cli run --rm cli holosmith ...` against `/var/lib/holosmith/config.toml`. The controller refuses a machine
its preflight cannot pass — daemon, git, disk — prints one sentence per failure naming the fix, and Compose restart-loops
the service; `--backend stub` skips the provisioning checks. Facts that cost an hour when you learn them the hard way:

- **A mount source must be a path the daemon can see, and `-v` does not say when it is not.** Docker resolves a bind
  source in the *host's* namespace, so a `mktemp -d` under a tmpfs `/tmp` becomes an empty root-owned directory with no
  error anywhere: the agent gets an empty `/work` and a `.git` that is not the repository. Keep scratch repositories
  under `target/` and create every Compose bind source before `docker compose up`.
- **`docker_host`**: unset means `unix:///var/run/docker.sock`; a rootless daemon lives at
  `unix:///run/user/<uid>/docker.sock`; `tcp://` and `ssh://` are the other accepted spellings, and `ssh://` is
  reported *not checked* rather than passed. `permission denied` on the socket means the host account needs the `docker`
  group, and the container's `HOLOSMITH_GID` must be able to read the mounted socket.
- **Docker Desktop's published ports are the VM's**: a `-p` port is reachable from that machine and not from a phone,
  which is why the listener is the controller's own process.
- **The container appears seconds after the step returns**, and a killed `docker` CLI does not stop its container:
  anything that inspects a session waits for the row to say `idle`, and the next boot's reconcile is what makes a leftover
  boring.
- **A session's files**: the worktree is `<projects_root>/.worktrees/<id>` on branch `agent/<id>`, made with
  `git worktree add` from a commit the repository already has — no fetch, no remote — so a repository with no commit
  cannot be provisioned from. The mounts are the worktree at `/work`, the repository's `.git` at its own host path, and
  `.git/hooks` + `.git/config` read-only over it (ADR-0035). The agent's `pi-home` and its logs live under the **data
  root**, so a Docker session's data root has to be a path the daemon can see too. Every start writes
  `<data>/sessions/<id>/pi-home/gitconfig` and names it with `GIT_CONFIG_GLOBAL`, which is what lets a plain `git commit`
  in the container work: without it the image has no author to stamp and git refuses (ADR-0103).
- **The container is the agent**, and its shape is one value (ADR-0039, `container.rs`): attached (`-i`, never
  `--detach`), `--rm --init --cap-drop ALL --security-opt no-new-privileges`, one `--internal` network per session
  (`agents_<id>`), the six standard mounts (the four git paths, pi's directory, and this binary read-only at its own path
  for the pty helper, ADR-0136) plus, for a Sysbox session when `machine_build_cache_gb` is non-zero, the host-owned
  machine build cache scopes mounted read-only at `/var/cache/holosmith/buildkit/{base,project}` with a per-session
  writable `index.json.lock` overlaid, the four switches that keep pi off the network (`NO_PROXY=key-proxy,mcp-proxy`,
  `PI_OFFLINE=1`, `PI_SKIP_VERSION_CHECK=1`, `PI_TELEMETRY=0`) and `TERM=xterm-256color`, without which a container
  started without a local terminal has no terminal type for pi's screen. Its main process is `holosmith pty --protocol 1
  -- pi …` — the helper, with pi on the pty it owns (ADR-0137) — so the container lives as long as the helper and the
  helper exits with pi's code. A **Sysbox** session's launch is `--runtime sysbox-runc --user 0:0` so `session-init`
  starts the inner `dockerd`, mounts `<data>/sessions/<id>/docker` at `/var/lib/docker`, waits for the socket, then
  drops to the worktree uid for the helper and `pi`; it still has no host Docker socket, no `ssh` and no `--privileged`.
  **Two questions are asked of the image before that launch, once per image per process**: the pi version, asserted
  against the one `compose.yaml`'s `x-build-args` pins, and whether it carries the delegation extension, which decides
  whether the launch carries `-e /usr/local/lib/node_modules/pi-subagents`. The second is a fact about the image and not
  about a session — a host cannot read a container's filesystem — and the launch line names the answer (`(pi <version>,
  subagents present|absent)`), because pi fed an `-e` for a path that is not there prints one error and exits instead of
  starting (ADR-0155). "Ready" is the **first bytes** off the helper, under a 30 s bound. Every start is `docker rm -f`
  then `docker run`, serialised per session (ADR-0037). **Typing reaches the terminal through one WebSocket per pane**
  (`GET /api/sessions/{id}/terminal`, ADR-0138), which attaches to the pty the launch made and never spawns one. There
  is no prompt route: typing is the pane's, and the turn the server used to run retired with the transcript (ADR-0147).
- **The isolation is measured at every boot** (ADR-0044): a probe from `base_image` on a temporary internal network.
  `Passed` is a debug line, `Unknown` (no image, no daemon, a probe that did not finish) one warn, and `Failed` refuses
  the boot with the sentence naming what was reached. `stub` runs neither, and the broker's selftest cases print one
  `SKIP` without a daemon.
- **The fixed Compose session proxies are long-lived.** `egress-proxy`, `key-proxy`, `mcp-proxy` and `pinned-proxy` run
  on the `egress` network; the broker only creates each session's internal network and attaches those existing
  containers under their aliases. It never starts or replaces a proxy, and a session's delete leaves the proxies alone.
- **The TLS proxy is a separate fixed service.** `tls-proxy` (`holosmith-tls:local`, root Dockerfile target `tls`,
  `holosmith proxy tls`) is host-network, unprivileged (`cap_drop: [ALL]`, no capabilities added or file capability,
  `no-new-privileges:true`), and is not a session proxy or on `egress`. It derives its one site host and port from
  `https://` `control_origin` (a valid non-zero port; use an unprivileged port such as 8080 because it holds no
  capabilities; the default `http://localhost:8080` stays valid for local controller use), discovers `tailscale0`'s
  single IPv4 address, binds that address on the origin's port, fails
  closed without it (never `0.0.0.0`, loopback or another interface), renders Caddy's internal-CA Caddyfile under
  `<data_root>/tls`, exposes the relative `<data_root>/tls/root.crt` symlink and forwards WebSocket/SSE to the
  configured loopback `control_listen` (default `127.0.0.1:8080`), refusing a non-loopback or port-0 `control_listen`. Operators set the same tailnet name in `allowed_hosts`, install the **TLS root** (`root.crt`) on devices, and
  `docker compose restart controller tls-proxy` after an origin/data_root edit. It injects no `Tailscale-User-Login`
  header, so `owner` is not enforced through it; Tailscale/Headscale and tailnet ACLs are the prerequisite. No doctor
  check is added for it (ADR-0213).

## The Compose stack and updates

`compose.yaml` is the single-machine stack and its names are fixed:

- Services and container names: `controller`, `broker`, `egress-proxy`, `key-proxy`, `mcp-proxy`, `pinned-proxy`,
  `tls-proxy` and `dictation`; profile-gated `cli`, `workspace` and `updater` (the updater service is built, not started,
  by the stack). Images: `holosmith-controller:local`, `holosmith-broker:local`, `holosmith-proxy:local`,
  `holosmith:local`, `holosmith-workspace:local`, `holosmith-updater:local`, `holosmith-tls:local` and
  `holosmith-dictation:local`. Networks: `egress` (fixed, non-internal) and the project-scoped `dictation` bridge network
  for `dictation`, which publishes `127.0.0.1:8091` loopback-only and is never attached to `egress` or a session network.
- Session names: container `s_<id>`, network `agents_<id>` (internal), companion `c_<session>_<name>`, self-test probe
  network `holosmith-selftest`, proxy aliases `egress-proxy`, `key-proxy`, `mcp-proxy`, `pinned-proxy`.
- `x-build-args` at the top of `compose.yaml` is the one tracked source for pinned builder images and build inputs
  (rust, node, alpine/debian/ROCm bases, the Caddy pin, pi and subagents versions, Docker packages, musl toolchain URL
  and SHA-256, whisper-rs-sys crate URL and SHA-256, Khronos Vulkan-Headers URL and SHA-256). The Dockerfiles declare
  `ARG` names and repeat no value; the
  workspace target exports the values as `ENV`; the binary's embedded pins read the same compose values when built
  (ADR-0201).
- The root `Dockerfile` has ten targets: the eight default service images `controller`, `broker`, `proxy`, `tls`, `cli`,
  `workspace`, `updater` and `dictation`, plus the AMD GPU overlay targets `dictation-vulkan` and `dictation-rocm`. Each
  service image contains only the binary and runtime tools it needs. The `controller` image has git, openssl and
  certificates and no Docker socket; the `broker` image holds the main `holosmith` helper/product binary,
  `holosmith-broker` and Docker CLI and has the healthcheck, staging the helper at `<data_root>/bin/holosmith` for
  sessions to mount; the `proxy` image holds `holosmith-proxy` on Alpine with openssl and certificates; the `tls`
  image holds `holosmith-proxy` and the pinned Caddy binary with ca-certificates and iproute2 and no file capability;
  the `dictation`/`dictation-vulkan`/`dictation-rocm` images hold `holosmith-proxy` and the whisper.cpp-backed C++
  worker with only its runtime libraries (the ROCm builder and runtime use the pinned ROCm base image, for which
  whisper.cpp requires HIP >= 6.1);
  the `cli` image holds the main CLI, git, openssl and Docker CLI/Compose; the `workspace` image holds the pinned Rust, Node and
  musl toolchain plus the operator tools; the `updater` image holds `holosmith-updater`, git, Docker CLI, buildx and
  Compose and no source-fetching client. No service build calls `scripts/build.sh`.
- `controller` and `broker` expose `--healthcheck`: the controller probes `/api/health` through its loaded config and
  validates the five-key payload (`name`, `version`, `uptime_s`, `machine_name`, `draining`); the broker connects to its
  configured Unix socket (`<data_root>/run/broker.sock`) with a bounded timeout and expects a Ping/Pong answer. The
  four session proxies, `tls-proxy` and `dictation` have no healthcheck and use `restart: unless-stopped`.
- Fixed layout `/var/lib/holosmith`: `config.toml`, `data/`, `data/secrets/` (0700), `data/tls/` (0700),
  `data/dictation/` (0700, operator-provided `model.bin` 0600), `projects/`; update state lives
  under `data/update/`. `.env` carries `HOLOSMITH_UID` and `HOLOSMITH_GID`, plus the optional `HOLOSMITH_VIDEO_GID`
  and `HOLOSMITH_RENDER_GID` used only by the GPU overlays (`compose.vulkan.yaml`/`compose.rocm.yaml`). Every deployment command runs from the
  deployment checkout's project root; Compose passes `${PWD}` as `HOLOSMITH_DEPLOYMENT_ROOT` and `${HOME}` to the
  broker, and mounts the deployment checkout read-only at `/deployment` for validation. Compose mounts the same
  absolute `/var/lib/holosmith` path into `controller`, `broker`, `cli` and `tls-proxy`; the four session proxies mount `config.toml`
  read-only (plus `data/secrets` for `key-proxy` and `mcp-proxy`); `tls-proxy` also mounts `config.toml` read-only and
  writes `<data_root>/tls`; `dictation` mounts `config.toml` and `data/dictation` read-only with `create_host_path:
  false` on its own bridge network and loopback publish `127.0.0.1:8091`; `workspace` mounts the checkout and the
  Docker socket; `broker` and `cli` also mount host `/dev` read-only (ADR-0218). Config and git credentials bind
  read-only with `create_host_path: false`, so the operator creates them first.
- `key-proxy` and `mcp-proxy` mount `/var/lib/holosmith/data/secrets` read-only as the owner. The broker attaches
  existing proxy containers to a session network under their aliases; it never starts or replaces proxies.
- **Dictation is a fixed local service.** `[dictation]` has only `enabled` (default `false`), `language` (default
  `"en"`) and `gpu` (default `"off"`); the operator-provided model lives at `<data_root>/dictation/model.bin` and is
  never built into an image or downloaded. The service reads config once at startup and the controller snapshots
  `enabled` and `gpu`, so an `enabled` or `gpu` change needs `docker compose restart controller dictation` (a
  `language`-only change needs `docker compose restart dictation`); `gpu` selects the AMD-only
  `compose.vulkan.yaml`/`compose.rocm.yaml` overlay (no NVIDIA/CUDA, no CPU fallback; the updater selects the overlay
  from the key and a malformed `gpu` fails closed before any Docker call). The controller owns status, PCM framing,
  energy VAD, partial scheduling, final assembly and the one machine-wide hold; the server sanitizer is authoritative
  and partials never touch the pty, while the browser inserts the final text once through the terminal WebSocket as
  keyboard bytes with no Enter. Audio and transcript text are never
  logged, persisted, put in the database, events or session record. `doctor` reports a missing/unreadable model
  (`info` under `--quick`, `fail` under `--full` when enabled, silent when disabled) and a `--full` backend mismatch.
  The terminal bar is a deliberate ADR-0152 exception (ADR-0214) and the retired key row does not return.
- Updates are replacing the stack by hand with `docker compose up -d --build` from the deployment checkout, or from
  the app through the ephemeral `holosmith-updater` container. The updater archives the local `master` (ignoring
  uncommitted changes), reads `[dictation] gpu` from the fixed read-only `config.toml` to select
  `compose.vulkan.yaml`/`compose.rocm.yaml`, rebuilds its own image then the core stack, polls health, records the
  deployed commit under `data/update/deployment.json`, and rebuilds the recorded previous commit when the new stack
  fails. Running sessions
  are dropped and no drain is performed. A browser press is `POST /api/update`, status is `GET /api/update` and its
  log `GET /api/update/log`; when the last update failed or rolled back, `POST /api/update/repair` creates an Update
  repair session; the app's app bar menu opens the Update sheet. There is no release tree, `current`
  symlink, promotion, remote deploy, signed manifest, systemd unit, or synthetic rollback image tag. The updater
  container is the one container request allowed to mount the host Docker socket; it is broker-composed and fixed,
  and its name is the single-flight lock. The database's single-schema refusal is a manual delete-and-recreate
  operation by the operator, never automatic; a schema bump makes the update fail health and roll back.
- Image subcommand: `holosmith image build <project>`, `holosmith image build --base`, `holosmith image build --force`,
  `holosmith image run <project> -- <cmd>`. Base and project images are lazily built by the broker, not Compose services;
  there is no product image build verb.
