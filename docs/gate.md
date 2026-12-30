# The gate

What `scripts/verify.sh` measures, in the order it measures it, and indicative costs.
[Back to README](../README.md). The gate's rules and tiers are in [AGENTS.md](../AGENTS.md); this page is the map of
what it runs.

The gate runs in the workspace Compose service, which carries the pinned Rust, Node and musl toolchain. On a fresh
checkout copy `.env.example` to `.env` and set `HOLOSMITH_UID` and `HOLOSMITH_GID` first (or export both variables),
because the service runs as that user. The two required ids are the whole base requirement; the optional
`HOLOSMITH_VIDEO_GID`/`HOLOSMITH_RENDER_GID` are read only by GPU overlay commands (`compose.vulkan.yaml`/
`compose.rocm.yaml`) and are ignored by the CPU stack:

```bash
docker compose --profile workspace build workspace
docker compose --profile workspace run --rm workspace scripts/verify.sh
```

No host Rust or Node installation is required. A host with the pinned toolchain or a Sysbox session whose inner daemon
answers `docker info` can also run `scripts/verify.sh` directly. The case and phase names below match
`scripts/verify.sh --list`, which is authoritative; compare this page with it after gate changes and sync any renamed
case or phase. Costs here are indicative, not timings recorded from a run.

## Three suites, one set of facts

| Suite | Command | Who runs it | What it is |
| --- | --- | --- | --- |
| worker | `scripts/gate-quick.sh <binary>...` (or `--lib-only`, `--list`) | an agent's own turn, in the workspace service | `fmt`, `clippy`, `web` when `web/dist` is present, `cargo test --lib`, then only the integration binaries it was named |
| proof | `scripts/verify.sh` | the parent, at the end | the whole gate below, including the workspace toolchain, the Compose stack case and the controller phase's boots |

`--no-build` keeps the artifact already in `dist/` and skips `web`, `build` and `embed`; `--keep` keeps the work dir of a
green run. `--case <name>` (repeatable) and `--phase <name>` run a **selection** instead: the phases those cases
belong to, plus the two artifact phases when one of them is a controller case, with every phase the selection does not
reach printing one `SKIP <phase>:` line that names it rather than a phase mark. `--list` prints the selection's
vocabulary — one `<phase> <case> <tier>` line per case, where the tier names what measuring the case needs: `sandbox`
needs no Docker daemon, `daemon` needs a reachable one because its subject is a container, a session network, an image
or a machine in one, and `network` is a `daemon` case whose measurement builds an image and so needs the pinned source
that build fetches (ADR-0179). A name that is neither a case nor a phase exits 2 with the names, before the run claims
anything.

## Before the first phase

| Item | Cost | What it is |
| --- | --- | --- |
| cleanup + claim (`scripts/gate-cleanup.sh`) | under 1 s | kills what a *killed* run left behind, then writes `target/verify-run-<pid>/owner`, the marker every child of this run carries |
| `scripts/check-crate-set.sh` | under 1 s | is this repository's image vendored from this `Cargo.lock` and this `web/package-lock.json`? **exit 3** and one sentence per stale set when it is not — a stale image, not a code fix; absent markers (a host or the workspace image) pass |

Both run ahead of the phases, and neither is counted as one. The crate-set check is this repository's own; a project
that vendors content copies the recipe's two `sha256sum` clauses and writes a script of its own (ADR-0127).

## The phases, cheapest first

| Phase | Command | Cost (indicative) | What it proves |
| --- | --- | --- | --- |
| `fmt` | `cargo fmt --check` | seconds | the tree is formatted |
| `clippy` | `cargo clippy --all-targets -- -D warnings` | under a minute warm | no lint, and warnings are errors |
| `web` | `scripts/build-web.sh`, when `web/dist` is present; `SKIP` with the reason when not | seconds warm | the app the `test` phase asserts was built by **this run** |
| `test` | `cargo test`, with `HOLOSMITH_REQUIRE_WEB=1` when `web/dist` is present | minutes warm | unit tests and integration binaries, against a real daemon where one is there |
| `quick` | `case_gate_quick` | seconds | the worker gate's contract — names, refusals, footer, `web` phase order — and one end-to-end run with a stand-in engine |
| `summary` | `case_gate_summary` | seconds | this run's last line in every shape, the selected-run sentence, counts, `SKIP` honesty, and the `image build`/`image run` site accounting |
| `cleanup` | `case_gate_cleanup` | seconds | the cleanup script's contract: marker, stale record, lock fallback, and a registered worktree this host cannot see skipped rather than refused |
| `selection` | `case_gate_selection` | seconds | the selection itself: `--list` against `case_*`, tiers against case bodies, the refusals, selected-run footer and `SKIP <phase>:` lines |
| `build` | `scripts/build.sh` | minutes | `scripts/build-web.sh` (`npm ci` when needed, `npm test` and the Vite build), the workspace binaries in `dist/<triple>/` with their `.sha256` files, and `scripts/check-static.sh` (statically linked, empty `readelf -d`, version/tag/commit, and the empty-root container run). `scripts/build.sh` is a test helper here, never a Compose image build |
| `embed` | `scripts/check-embed.sh` | under a minute | app present, app absent (placeholder), app required and absent (red) |
| `controller` | `phase_controller`: every `controller` case against `dist/<host-triple>/holosmith-controller`, `holosmith-broker` and `holosmith-updater` beside the `holosmith` CLI | several minutes | the shipped controller and broker serve: boot, API, events, container paths, proxies, Compose stack, schema refusal, and the updater binary over a real archive |

A full green run's last line on a host, or in a Sysbox session whose inner daemon answers `docker info`, is
`verify: <n> assertions, ok`. A selected run prints a sentence above its last line naming what it did not run and ends
`verify: <n> assertions over <k> of <m> cases, ok`. The `build` phase's `scripts/check-static.sh` compares the
`holosmith` artifact's `git_tag` and `commit` with this tree's current `git describe --tags --always --dirty` and
`HEAD`: an artifact from another tree or built before a later commit refuses (`git_tag … is not this tree (…): re-run
scripts/build.sh`, and the same for `commit`), and so does a tree that was clean at build time and is now dirty,
because its description gains `-dirty`. Edits made while the tree is already dirty change neither `git_tag` nor
`commit`, so the check still passes; it refuses only after a later commit or a changed description, when the artifact
must be rebuilt.

## Three shapes of run, and two of them say less

Three shapes of **claim** — every phase where a daemon answers (a host, the workspace service, or a Sysbox session's
inner daemon), a daemon-free session's, and a selection's, which is smaller than both — and **four last lines**, because
a selected run ends in the full-gate shape or in the daemon-free session's.

| The run | Its last line |
| --- | --- |
| host, workspace service or Sysbox session with an answering inner daemon, every phase | `verify: <n> assertions, ok` — byte for byte, whatever the counts are |
| daemon-free session, every phase | `verify: <n> assertions, <u> checks named above as not measurable here by this gate's own cases: a session's container holds no Docker daemon, so this run is the daemon-free half and the tree is not proven` |
| host, workspace service or Sysbox session with an answering inner daemon, selected | `verify: <n> assertions over <k> of <m> cases, ok` |
| daemon-free session, selected | `verify: <n> assertions over <k> of <m> cases, <u> checks named above as not measurable here by this gate's own cases: a session's container holds no Docker daemon, so this run is the daemon-free half and the tree is not proven` |

The daemon is ADR-0171's dimension, refined by ADR-0200. A host's line is unchanged whatever its daemon answers. The
mode is the product's session signal `HS_SESSION_ID` **plus whether a working Docker daemon answers** (`command -v
docker` and `docker info`): a Sysbox session's `session-init` starts an inner daemon local to the container (no host
socket and no `ssh`), so `docker info` answers, the daemon, network and image cases run, and the run ends with the
full-gate line. Only a session with no answering daemon is daemon-free mode, and that is the line that names what it
could not measure. `case_gate_summary` asserts the predicate over stand-in `docker` CLIs and `scripts/verify.sh`'s tail
reads `gate_daemon_free_session`.

`<u>` is the number of `skip` calls this run made: the checks **this gate's own cases** named as not measurable, which
is what the sentence says — a phase's own skip (`--no-build`, a tree with no `web/dist`) prints its line through
`skip_phase` and is not counted, because a phase is not a case. Every case's skip is `skip` in `scripts/verify.sh`, which
prints the case's own line and appends one to a file in the work dir — a file because an append survives a command
substitution, a pipeline or a backgrounded case, where an increment would be lost. It is deliberately **not** every
`SKIP` line in the log: `cargo test`'s daemon-shaped binaries, `scripts/build.sh` and `phase_controller`'s own tally of
its cases print lines of their own, and this run keeps no log of its output to count them from. The **exit status is 0
in every shape**: a `SKIP` measures nothing and is never a red gate. The `summary` phase asserts every sentence word for
word, that a daemon-free session's line withholds `ok` however its count reads, that `skip` is the one caller's skip
site, and that every `image build` and `image run` in the script is `run_build`'s or a direct read carrying a
`# build-status:` line (ADR-0167 D3, ADR-0171, ADR-0200).

What a **daemon-free** session's run can never measure is the controller cases whose subject is a container, a session
network, an image, or a machine in one; `--list`'s third column says the tier one case at a time — `daemon` and
`network` are a daemon-free session's `SKIP`. A Sysbox session's inner daemon measures the `daemon` and `network` tiers
too. A case that needs `python3` or `git` prints its own `SKIP` where the image lacks it; this repository's own project
recipe installs both. The same facts are what `cargo test`'s
daemon-shaped integration binaries skip in a daemon-free container. A daemon-free session's proof of the tree is
therefore `scripts/gate-quick.sh` over the binaries a change touched plus the host's run (or a workspace or Sysbox
session's full run).

### The selected shape

`--case <name>` (repeatable) and `--phase <name>` make a run that is not every phase and not every case. It is a smaller
run, `ok` on it is a true claim about what it ran, and it is never the proof — so it spends **two** lines, and the last
one still fits `case_gate_summary` and `tail -n 1`:

```text
verify: --case case_health selected 1 of <m> cases, and every phase printed as SKIP above did not run
verify: <n> assertions over 1 of <m> cases, ok
```

The sentence above the last line is `gate_not_run`'s, and only a selected run prints it: the selection's own words, the
cases it dispatched, and the cases the gate has — `<m>` derived from the same list `--list` prints, never a number
written down in a document or a comment.

What a selection reaches is one rule per kind, and the gate's own case asserts both arms:

- a **case**-shaped selection reaches the phases its cases belong to, plus the two artifact phases when one of them is a
  controller case — those cases are facts about the binaries in `dist/<host-triple>/`, so they are worthless against
  artifacts this tree did not build. Every other phase prints one `SKIP <phase>: --case <name> names cases and not this
  phase, so this phase did not run`;
- a **phase**-shaped selection reaches the phase it names and what that phase needs first: `test` asserts the app the
  `web` phase built, and `controller` is facts about the artifact the two artifact phases write. Its `SKIP` lines say
  `--phase <name> names one phase and what that phase needs first`.

`fmt` and `clippy` are reached by neither: they are tree-wide. A caller who wants them alone says `--phase fmt`. Naming a
case and a phase in one run is misuse (exit 2), as is `--list` with a selection, `--phase` twice, and a flag whose name
is missing. The controller cases run in list order, not argument order, because a later case may read a session, worktree
or row an earlier one left; a case that depends on an earlier one needs both named.

## The controller phase

The phase starts a shared stub-backed `holosmith-controller` boot (with `holosmith-broker`, `holosmith-updater` and
the `holosmith` CLI in `dist/<host-triple>/`) under `$WORK` on a random port with `backend = "stub"`, and runs the cases
in order. A case whose subject needs a real daemon or its own data root boots its own controller, and its own broker only
when its backend is daemon-backed. A stub-backed case that boots its own controller starts no broker, and a case with no server
subject (such as `case_project_file`) boots neither. Every shared API request is a `/dev/tcp` fetch: no curl, no jq.
Each case prints `ok <case>` only once it passed, so the log names the check behind every verdict.

| Group | Cases | What it covers |
| --- | --- | --- |
| boot, backend and shell | `case_health`, `case_schema_version`, `case_sessions_table`, `case_events_table`, `case_app_shell`, `case_api_not_found`, `case_backend_from_config`, `case_schema_mismatch` | `/api/health` with its five keys, the schema version in the banner and database, the current tables, the app shell, the 404 envelope, `backend = "stub"` taken from the config file, and a database recording an older or newer schema version refused before writes with the exact mismatch sentence naming the database and data directory (doctor prints the same refusal) while no data is deleted |
| browser-facing guards | `case_guard_bad_host`, `case_guard_bad_origin`, `case_guard_bad_client`, `case_guard_bad_owner`, `case_guard_passes`, `case_guard_loopback_origin`, `case_health_is_exempt` | the four guards' codes, the passing request, the loopback spelling, and `health` exempt |
| event log | `case_events_stream` | the stream, replay from `Last-Event-ID`, and monotonic seqs with gaps |
| session lifecycle over HTTP | `case_create_session`, `case_create_is_idempotent`, `case_create_bad_project`, `case_provisioning_steps`, `case_state_transition_payload`, `case_sessions_list`, `case_session_detail`, `case_session_screen`, `case_resume_on_an_idle_session`, `case_resume_unknown_session`, `case_delete_without_the_client_header`, `case_delete_session`, `case_delete_keeps`, `case_stopped_expiry`, `case_idle_stop`, `case_drain`, `case_drain_restart`, `case_delete_unknown_session`, `case_create_at_cap_evicts`, `case_resume_at_cap_evicts`, `case_create_at_cap_refused`, `case_exit_classification`, `case_project_create` | create/202/409/422, idempotence, the four provisioning steps and the state payload, list, detail, the session screen, a resume's refusals and an unknown id's, delete without the client header, delete and the record it keeps, stopped expiry, an idle stop by the sweeper, drain and drain restart, the cap's eviction by a create and by a resume, the cap's refusal, exit classification, and the app's New project press — a project on `master` holding its own `holosmith.toml`, `409` on a second press, the list that offers it, and a create in it |
| pwa and shell | `case_pwa` | the manifest, the icons, the shell and the cache-less worker an install needs (ADR-0163). There is no subscription store: Web Push retired with the turn it existed for (ADR-0147). The app has four screens: the sessions list, one session's terminal, the Retrospective screen the app bar menu opens, and a report at its own address |
| retrospective | `case_retrospect_api`, `case_retrospect_trigger`, `case_retrospect_screen` | the status JSON and report listing/reading with boot staging cleanup, the trigger guard and unavailable envelope, and the served shell/bundle for the restored menu and Retrospective screens; controller tests also execute the staged `read_jsonl_record` extension over a record longer than 50 KB |
| git and worktree | `case_worktree`, `case_worktree_refusal`, `case_changes`, `case_changes_diff`, `case_changes_screen`, `case_merge`, `case_merge_strategies`, `case_merge_guards`, `case_publish`, `case_backup`, `case_delete_takes_everything` | a real repository: worktree and its refusals, changes, diffs, the screen, merge and its strategies and guards, publish, backup, and a delete that takes everything the session named |
| docker backend | `case_broker_daemon`, `case_docker_preflight`, `case_container_mounts`, `case_agent_launch`, `case_terminal_chunks`, `case_terminal_pane`, `case_docker_resume`, `case_reconcile`, `case_reconcile_orphans`, `case_network_selftest`, `case_companions`, `case_controller_no_docker`, `case_root_refusal` | the broker's own socket and session operations on a real daemon, the preflight, the hardened `.git` mounts on a real daemon, an agent launch whose container's main process is the terminal's helper (`pty --protocol 1 -- pi …`), the terminal's recorded chunks, a pane on a real pty — typed bytes and the command they run, a resize read back with `stty size`, a reconnect's replay, a resume from the seq a pane drew, two panes at two widths, and the pane a stopped session ends and a resume brings back (`case_terminal_pane`, ADR-0144) — a resume, reconcile and its orphan sweep, the isolation self-test, fixture companions, a controller with no Docker socket or CLI, and a root container refusal |
| proxies | `case_key_proxy`, `case_key_proxy_request`, `case_mcp_proxy`, `case_mcp_proxy_request`, `case_egress_proxy`, `case_pinned_proxy`, `case_tls_proxy`, `case_internet_toggle` | `egress-proxy`, `key-proxy`, `mcp-proxy` and `pinned-proxy` by their bytes (with a stand-in `openssl`), the TLS proxy's origin, control_listen and tailnet refusals, rendered internal-CA Caddyfile, state modes, relative root symlink and moved data root (with the shared stand-in `ip`/`caddy` fixtures), the Internet-access toggle on two real networks, and the fixed names and aliases the broker attaches |
| doctor and disk | `case_doctor_quick`, `case_runtime_device_catalogues`, `case_doctor_tool_key`, `case_doctor_full`, `case_project_file`, `case_disk_floor`, `case_disk_quota` | `--quick`, the runtime/device catalogue lines doctor prints through the artifact and the broker's filtered logical catalogue test for `--runtime`/`--device`/`--group-add`, absent-path device fallback and the `runtime_unavailable`/`unknown_runtime`/`device_not_allowed` refusals (separate broker tests cover Docker create-refusal retry, all-or-nothing and `invalid_device`/`unknown_device` refusals), the tool-key and `linear` findings, `--full`, the dictation model (`info` when missing in `--quick`, `pass` when present, absent when disabled) and `--full` backend mismatch (`fail`) and unreachable-status (`unknown`) lines over a loopback status stand-in (the `--full` missing-model `fail` is covered by doctor's integration tests, not this case), doctor's reading of a project's `holosmith.toml` and its resolved project tags, the disk floor and the disk quota |
| updater | `case_update` | the updater binary over a real git archive with a stand-in `docker` CLI, a fixture `--config`, and a health answer: ignores the dirty working tree and checked-out branch, no-ops when local `master` equals the recorded deployment, builds its own image first, requires a fresh healthy controller, records the deployed commit, rebuilds the previous commit on a failed update, adds the matching `compose.vulkan.yaml`/`compose.rocm.yaml` overlay to `compose up` only for configured GPU backends, and fails closed on malformed `[dictation] gpu` before any Docker call |
| images and builds | `case_image_fetch`, `case_base_image_fetch`, `case_images`, `case_compose_stack`, `case_tls_proxy_serve`, `case_project_image`, `case_project_image_failure`, `case_base_image_lazy`, `case_session_build`, `case_image_run`, `case_build_cache` | the lazily built base image and this repository's own project image through the CLI, each pinned fetch classified as exit 4 rather than a broken recipe, a project's own image built by the first session that needs it and not rebuilt by the next two, a recipe that does not build leaving its tail on the row and its whole log on disk, the base image rebuilt when a session finds it absent, a build in a session's shape on a fixture project, `holosmith image run`, the host machine build cache's export, import gate and `--force` bypass on a real daemon, `case_compose_stack`: a real Compose build of the root Dockerfile's eight default service images (`controller`, `broker`, `proxy`, `tls`, `cli`, `workspace`, `updater`, `dictation`), a workspace toolchain smoke (`cargo`, `rustc`, `node`, `npm`, the musl cross compiler, `openssl`, `docker compose`, `python3`, `rg`), `holosmith-tls:local` and `holosmith-dictation:local` smokes, overlay config rendering with and without the optional GPU group ids, and a start from a generated override that asserts controller/broker healthchecks, the broker's read-only `/dev` mount, the four session proxies' running state/mounts/security, the dictation service's running state, hardening, 2 CPUs, loopback-only port, strict read-only config/model mounts, bridge network and absence from `egress`, the tls-proxy HTTP-origin refusal and its host-network/capability/mount shape without attaching it to `egress`, and negative healthchecks; and `case_tls_proxy_serve`, which runs the built Caddy image against a node upstream to assert TLS verification, Host/Origin/path forwarding, WebSocket 101, unbuffered SSE, IPv4-only :8080 sockets and moved-data-root CA preservation |

### A gate boot is another machine

A gate case boots its own controller state under `target/` or a case work dir and owns the fixed names it creates:
session containers `s_<id>`, session networks `agents_<id>`, companions `c_<session>_<name>`, the four fixed session proxy
containers `egress-proxy`, `key-proxy`, `mcp-proxy` and `pinned-proxy`, the fixed `tls-proxy` container when a
case measures it, the fixed `dictation` container when the Compose case starts it, and the self-test probe network
`holosmith-selftest`. **A gate run on a machine that is serving therefore leaves that machine's existing containers,
proxies and `egress` network alone**: a case creates its own fixture proxies when it needs them, compares any shared
fixture ids before and after, and removes only what it created, by id, with cleanup recorded so a failure in between
cannot leave them for the next run.

`case_compose_stack` never collides with a live stack: it writes a generated Compose override with a unique project
name, a unique host root mapped to `/var/lib/holosmith`, unique host ports (controller and the loopback-only dictation
port) and a unique network name (and prefixed container names when any fixed-name service container exists, including
`tls-proxy` and `dictation`), builds the eight default service images through Compose, runs the workspace toolchain
smoke and the `holosmith-tls:local`/`holosmith-dictation:local` smokes, starts the stack, asserts controller and broker
healthchecks, the broker's read-only `/dev` mount, the four session proxy containers' running state, mounts and
security, the dictation service's running state, hardening, 2 CPUs, loopback publish, strict read-only mounts, bridge
network and absence from `egress`, and `tls-proxy`'s generated HTTP-origin refusal (its smoke config leaves the default
`http://localhost:8080` origin so the service never touches a tailnet interface or binds its port on a host without
one), host-network membership, dropped-and-unadded capabilities, strict config bind and scratch root mount, and
absence from the project `egress` network; it removes its own project, root and networks through its trap.
`case_tls_proxy_serve` runs only after that image exists (and skips naming `case_compose_stack` or
`docker compose build tls-proxy` when it does not), uses the node test image as the upstream, and shares the upstream
container's network namespace so its `$node_ip:8080` listener never collides with a live stack's tailnet listener.
The gate sweeps its own containers and networks at its start and in its `EXIT` trap, so a killed run's leftovers are
the next run's problem rather than a live stack's.

### Where the time actually is

The gate prints no timings of its own. Costs on this page are indicative, not a recorded measurement; no full-run
timing table is recorded here, and costs move with the image layer cache and the machine. The rows that dominate are:

| Case | Why |
| --- | --- |
| `case_compose_stack` | builds the root Dockerfile's eight default service images through Compose (the two GPU overlay targets are not built by this case), runs the workspace, tls and dictation image smokes and starts the stack; the layer cache answers most of it after the first run, while the musl toolchain, web build and whisper.cpp compile dominate a cold one |
| `case_tls_proxy_serve` | requires `holosmith-tls:local` from `case_compose_stack` and the node test image; runs one real Caddy container and two 2-second SSE streams across the data-root move |
| `case_images` | builds the base and this repository's own project image through the CLI and asks them container questions; the base arm removes and rebuilds the base tag, asserts `fd` (with its symlink) and `rg` are present and search files offline under `--network none`, and the project arm removes its content-addressed tag and takes the cache-allowed build path (`--force` only when a container holds a tag). With BuildKit's default attestation suppressed, a cached base rebuild keeps its image ID, so the project's unchanged layers stay `CACHED`; a first build or a changed recipe still does the apt/npm/musl/crate network work |
| `case_build_cache` | three host-mode builds of one small fixture recipe over the base: an export, a cache-importing reuse and a `--force` rebuild; it removes stale `hs-cacheprobe` tags at start, removes its tag before reuse, and removes it at end |
| `case_idle_stop` | `idle_stop_min` is whole minutes, so the sweeper is measured at its one-minute floor |
| `case_terminal_pane` | one session, several panes and a container start per arm |
| `case_base_image_lazy`, `case_project_image` | a session's first start builds an image, and the next starts find it current |

In that indicative picture everything else is at or under a few seconds, and most controller cases are at or under one
second — they are HTTP and file facts about an artifact already running.

The gate measures the **shape** a session's build runs in on a fixture project: the invoking uid, `--network none`, a
cache that uid reads and cannot write, and npm's own sentence for a package the image does not hold (ADR-0128). A
project's build inside its own image — this one's included — belongs to that project's own CI (ADR-0131), with
`holosmith image run <project> -- <cmd>` giving that CI the same shape (ADR-0130).

## What a case needs, and what a SKIP means

A `SKIP` with its reason is a fact about *this machine*, never a defect in the tree: the case measured nothing, and its
`ok` line is withheld, so the run's last line counts them.

| Needs | Which cases |
| --- | --- |
| nothing beyond the artifact | the boot, guard, event-log, session-lifecycle and PWA cases — the cheap majority |
| a Docker daemon | the container, isolation, image and build cases, the session's terminal with a pane on it, the broker daemon cases, `case_compose_stack` (which also needs the Docker Compose plugin) and `case_tls_proxy_serve` (which also needs the built `holosmith-tls:local` image) |
| `$HOLOSMITH_TEST_IMAGE` (default `pi-agent:local`) | the container cases that use a stand-in agent image, the terminal cases, and `case_tls_proxy_serve`'s node upstream. A full run in a fresh Sysbox inner daemon seeds an stand-in over `holosmith-base:<version>` after `case_images` builds it and points the run at that tag, so these cases measure; an explicit `$HOLOSMITH_TEST_IMAGE` or existing `pi-agent:local` wins, and a daemon-free session or a run before the base exists still SKIPs naming the missing image |
| python3 | the cases that read a database or speak a socket by hand, `case_terminal_pane`, `case_compose_stack` and `case_tls_proxy_serve` |
| `git` and `tar` | `case_update`, which builds and extracts a local git archive for the updater binary (its own guard prints `SKIP` when either is absent) |
| a network for one pinned base | the image builds whose base, project image or musl toolchain fetches a pinned source: a host that cannot fetch ends the run with exit 4 and `UNREACHABLE <case>`, neither a red tree nor a quiet `SKIP` |
| a path short enough for `AF_UNIX` | cases whose sockets are under a deep checkout; each prints `SKIP … the socket path is <n> bytes and AF_UNIX caps one at 107` rather than failing |

**Browser dictation UX is not measured.** Microphone capture, pointer hold/release/cancel, safe-area and keyboard
placement, live draft rendering and insertion into the terminal are browser facts; `web/test/` covers the pure copy,
audio math, protocol and hold/stream rules, and the controller and proxy tests cover the wire and service contract
(ADR-0214).

## Four traps, in the order they bite

1. **`--no-build` measures whatever is already in `dist/`.** The controller cases are facts about that artifact and its
   sibling controller, broker and updater binaries, so an artifact built before the newest change can report an older
   schema or fail against the current tree. A full run runs `test` before `build` and then the `controller` phase, so its cases
   measure the artifact the `build` phase just wrote; after a change, a `--no-build` run is repaired by
   `scripts/build.sh` by hand. `--no-build` also skips `web` as well as `build` and `embed`.
2. **A stale artifact is red.** `scripts/check-static.sh` compares the artifact's `git_tag` and `commit` with this
   tree's `git describe --tags --always --dirty` and `HEAD`; an artifact built before a later commit, or on a tree that
   was clean and is now dirty (the description gains `-dirty`), fails `git_tag … is not this tree (…): re-run
   scripts/build.sh` (or the same for `commit`). A tree built while dirty reports a `-dirty` tag and passes while that
   is still the tree's description, so further edits made while already dirty are not detected; only a later commit or
   a changed description makes the check refuse, and the artifact must then be rebuilt.
3. **A Compose case must not take a live stack's names.** The fixed names are the serving machine's: a case that boots
   Compose uses its own generated project, root, port and network (and prefixes container names when any fixed-name
   container exists), and any fixture proxy container it creates carries a record of what it created and is removed by
   id. The daemon-facing cases still need the host's daemon, and those that use a stand-in session image need
   `$HOLOSMITH_TEST_IMAGE` or the stand-in the gate seeds over the base; each `SKIP` sentence names the missing image.
4. **Mount sources must be paths the daemon can see.** Keep scratch repositories under `target/`, never a `mktemp -d`
   under a tmpfs `/tmp`, which the daemon turns into an empty root-owned directory. A socket path must fit `AF_UNIX`'s
   107-byte cap; a deep checkout makes a case `SKIP` by name rather than fail.

## Re-measuring

The gate prints no timings of its own, so time it from outside: start it detached from the workspace service, write to
`target/verify-timed.log`, and poll the file rather than holding one call open for the whole run.

On a fresh checkout create `target/` first, because the redirect needs it to exist:

```bash
mkdir -p target
docker compose --profile workspace run --rm workspace scripts/verify.sh > target/verify-timed.log 2>&1 &
# poll target/verify-timed.log for the final `verify:` line
```

As above, a fresh checkout needs `.env` (or exported `HOLOSMITH_UID`/`HOLOSMITH_GID`) before any
`docker compose --profile workspace` command. `--list` prints the case vocabulary without running a gate:

```bash
docker compose --profile workspace run --rm workspace scripts/verify.sh --list
```

A run stopped by a red case measures only the phases and cases before it, so nothing it prints is a substitute for one
whole green run's tables. Update this page's case and phase names from `scripts/verify.sh --list` after gate changes;
the costs above are indicative, and this page records no measured timing table.

## A Sysbox session's acceptance measurements

A Sysbox session's full gate is measured by running `scripts/verify.sh` in `/work` with the session's inner daemon
answering `docker info`; the output stays in the session's log and the last line is the full-gate shape. The session's
three limits are the config's defaults (`container_cpus = 2`, `container_memory_mb = 4096`, `container_pids = 512`),
its disk cap is `session_disk_soft_gb = 40` over the worktree's `target/` plus the inner Docker storage
(`<data>/sessions/<id>/docker`, mounted at `/var/lib/docker`), and the host floor is `min_free_gb = 20`. The device
case is `case_runtime_device_catalogues`, which checks `doctor --quick` reports an absent mapped device and an unmapped
request as `info`, and runs the broker's filtered logical catalogue test: it measures `--runtime`, `--device` and
`--group-add`, device fallback when a mapped host path is absent (the requested device omitted and no device flags on
the container), the `runtime_unavailable`, `unknown_runtime` and `device_not_allowed` refusals, a present companion's
device arguments, and remove/recreate cycles that omit the device while the path is absent and carry
`--device`/`--group-add` again once it is present. Docker create-refusal retry, multi-device all-or-nothing,
`invalid_device`/`unknown_device` refusals and companion device refusal are covered by the other `broker_fake` tests,
not by this case; the device notice and its acknowledgement are covered by controller API and web node tests.

A real Sysbox session's acceptance runs used a project-image container started with `--runtime=sysbox-runc`, the
config's limits, `--cap-drop ALL` and `--security-opt no-new-privileges`, a short-path clone mounted at `/work`, and an
inner Docker storage directory mounted at `/var/lib/docker`. The session's inner daemon answered `docker info` and ran
the whole gate inside the session, ending `verify: <n> assertions, ok`; and a host-side run in a short-path checkout ran
the full gate on the host daemon. The session reaches pinned package and toolchain sources only through the fixed
`pinned-proxy` Compose service; the workspace service runs the same gate with the workspace image's toolchain.

The BuildKit Sysbox full-gate run of 2026-12-18 on this tree ended `verify: 1940 assertions, ok`, exit 0, in
2658.362435 s (about 44m18s). The worktree measured 9,843,156 KiB (9.39 GiB) and the inner Docker storage 16,674,260
KiB (15.90 GiB), 26,517,416 KiB (25.29 GiB) together, by the controller's `du -sk` and the broker's trusted read-only
helper argv (ADR-0205); the monitor's high-water minimum available was 18,104,360,960 bytes. Two `SKIP` lines: the
`web` phase had no `web/dist/index.html` in the fresh worktree, and `case_sysbox_session` skipped because the inner
daemon does not offer `sysbox-runc`; the summary counted 1 of 88 cases measuring nothing (`case_sysbox_session` has since
been removed from the gate, ADR-0207). The run seeded an unlabeled
stand-in image into the fresh inner daemon (`sh`, `git`, `node`, a non-root default user and a stub `pi` answering the
pinned version) because the host's `pi-agent:local` carried an older `pi`; that unlabeled stand-in, and the fact that a
real Sysbox session with no stand-in image seeded into its inner daemon `SKIP`s the cases needing
`$HOLOSMITH_TEST_IMAGE`, are validation limitations (ADR-0206); a full gate run now seeds that stand-in itself
(ADR-0214), so the missing-image SKIPs no longer apply there. Built inner Docker storage is kept until the session
is deleted through the broker helper (ADR-0195, ADR-0197, ADR-0205); no gate cleanup script runs. The measured wall exceeds the
default `idle_stop_min = 30`, so a detached full gate whose output goes to a log needs `idle_stop_min = 0` or a larger
bound, or the gate printing to the session's terminal.

Remaining unmeasured items are those deliberately outside this verification: physical device pass-through/hotplug (the
logical-device catalogue, fallback, notice and refusal paths are covered), and live external publishing.

## Child hygiene: a killed run's children are the next run's problem

`cleanup` is an `EXIT` trap, and SIGKILL runs no trap. A run that is killed — a worker's turn ending, a tool timeout,
`kill -9` — leaves its children reparented to `systemd --user`: a controller that holds a port, node stand-ins, python
servers. They do not exit on their own, and the gate never notices, so they accumulate across runs.

`verify.sh` therefore sweeps *before* its first phase and claims a record for itself (ADR-0089):

- `--claim` writes `target/verify-run-<pid>/owner` (`<pid> <starttime>`) and the run exports the directory as
  `HOLOSMITH_GATE_RUN`, so **every child a case spawns carries the marker with no spawn site opting in** — which is what
  makes the next case someone adds leak-proof too.
- The record is **not** removed when the run ends, not even a green one: the trap cannot know it left no survivor (one
  `extra_pid` slot is shared by several cases, and a case can forget its own child). The next run reports it, kills
  what still carries it, and removes it. That is one directory and one line of log per run, and it is what turns "every
  case behaves" into "the gate converges anyway".
- The sweep kills only processes carrying a **dead** run's marker (element equality on the NUL-separated `environ`, so
  `verify-run-12` never matches `verify-run-123`), and removes `target/verify-*-<pid>` whose trailing pid is gone. It
  never touches a container, a network, a session row, or anything outside a worktree's `target/`. **The run's own
  Compose/fixture containers and networks are the gate's to sweep and not this script's**, because a name this run
  created is the one handle a killed run leaves behind.
- **A registered worktree this host cannot see is skipped, not refused**, with one line naming it. `git worktree list`
  is the repository's answer and the repository is shared, so a session's container path (`/work`, `/home/node/…`) stays
  registered after its container is gone, and a gate that stopped over one would measure nothing on a machine that runs
  several sessions. A `--worktree` the caller names still refuses a missing path, because that one is a typo.
- A pid is evidence in one direction only: a live pid spares both a stale record and a stale directory, even when that
  pid belongs to something else. That is deliberate; the header of `scripts/gate-cleanup.sh` says why, and says not to
  "fix" it.
- A leak from before the marker is cleared once with `scripts/gate-cleanup.sh --legacy --dry-run` (read the listing),
  then `--legacy --yes`. It prints what it will kill first, refuses without a terminal or `--yes`, and only touches argv
  shapes this gate makes.

A cleanup problem warns and never fails the gate: a leftover listener on a pinned port already fails in the case that
wanted it.

A worker's full gate is **one run, at the end of its turn**. A second run answers a question the first is still
answering, and holding one `bash` call open for the whole run is the mistake this rule exists to prevent: the call
outlives the worker, and the run ends with nothing said. If the work is cut short, report the changed files, the gate
state you last saw and what remains, rather than begin again.

Run deadlines are not repository config **for the machine's own agents**: `timeoutMs` and `checkpointBeforeDeadlineMs`
live only in `~/.pi/agent/extensions/subagent/config.json` — the tracked copy is `.pi/subagents-config.json`, copied
there by hand — and they are **user-scoped**, so they apply to every project on the machine and to the end-of-turn
drain of a `pi -p` run. A new value takes effect in a new Pi session. A **session's** deadlines are repository config
and a different file: `[agent]`'s `subagent_timeout_ms` and `subagent_checkpoint_ms`, rendered into that session's
agent directory on every start.

The web app has its own gate:

```bash
cd web && npm ci && npm test && npm run build
```

The app is one dark surface with four screens: the sessions list, one session's terminal, the Retrospective screen
the app bar menu opens, and a report at `/retrospective/<stamp>` — with the two bottom sheets and no navigation but
the app bar's mark, wordmark, version and menu (ADR-0160, ADR-0211). A screen's words are `copy.ts`'s, and `npm test` —
the only gate with no browser in it — is what can see a sentence; the faces and the mark are files under `web/public`,
vendored rather than depended on, because a new npm package is a rebuild of the image this project's sessions run in.

`scripts/build-web.sh` runs `npm ci` unless `web/node_modules/.holosmith-install` is there and no older than
`web/package-lock.json`, so a half-finished install is a reinstall rather than a `tsc: Permission denied` two steps
later (ADR-0122). A `node_modules` that only exists is not an install: delete it, or let the guard do it.

## Fixtures

`tests/fixtures/node-project/` is the one fixture left: a project carrying node and no compiler, which
`case_session_build` and the gate's build case run in a session's shape. It is a fixture of an **image**, not of a
recording.

The five recorded pi turns and the replay that folded them through the production mapping are gone (ADR-0147). They
were the only automated driver the record mapping ever had, and a recording replayed through a mapping has nothing to
replay through once the mapping is deleted; what a session's output is now is bytes, and `case_terminal_pane` measures
those. **Do not re-record them**: a fixture whose subject does not exist is a file that can only drift.

## Prerequisites, and what a `SKIP` means

The Compose stack needs Docker Engine and the Docker Compose plugin (`docker compose`). Sysbox CE
(`sysbox-runc`, `sysbox-fs`, `sysbox-mgr`, registered as the Docker runtime `sysbox-runc`) is optional and
operator-installed; it is needed only by projects requesting `runtime = "sysbox"` (this repository's own project does),
and Holosmith never installs or escalates it. The workspace Compose service carries the pinned Rust, Node and musl
toolchain; no host Rust, Node, musl, openssl or systemd is required for deployment, tests or the gate. A host checkout
needs git for cloning and its own git credentials, and `~/.gitconfig` must exist because Compose mounts it read-only.

For a host that runs the gate outside the workspace service, `scripts/build.sh` refuses a cargo/rustc that is not the
version `compose.yaml`'s `x-build-args` pins; a session's compiler comes from its image, not the host. The musl
cross toolchain is in the workspace image and is fetched by the root Dockerfile build from its pinned URL and SHA-256;
the workspace image also carries Node and npm for `web/`.

Optional, and each one is a `SKIP` with a reason rather than a failure — a machine without it is supported:

- **python3**: the gate cases that read a database or speak a socket by hand and `case_terminal_pane`, which speaks
  the pane's WebSocket, print a `SKIP` where python3 is absent. `cargo test` covers the behaviour either way: **treat a
  `SKIP` line as "not measured here", never as a defect in your change.**
- **`$HOLOSMITH_TEST_IMAGE`** (default `pi-agent:local`): a Docker image with `sh`, `git` **and `node`** (the network
  self-test's probe is a node script, ADR-0044) whose default user is not root, for the daemon cases that use a
  stand-in session image (broker, container, terminal, self-test and internet-toggle). It is run
  as the config's `base_image`, so a development machine may point that key at an image it tagged by hand. A full gate
  run in a fresh Sysbox inner daemon, where neither the caller's image nor `pi-agent:local` exists, seeds an unlabeled
  stand-in over `holosmith-base:<version>` after `case_images` builds it (ADR-0214). The lazily
  built session base image is `holosmith-base:<version>`, which `base_image` defaults to (ADR-0057, ADR-0114,
  ADR-0117); this repository's own toolchain is its project image `hs-holosmith:<digest>` (ADR-0126).
- **`dist/x86_64-unknown-linux-musl/holosmith`, or `$HOLOSMITH_TEST_HELPER` naming another** — for the cases that
  launch a real session or check the static artifact. A session's container runs the **helper** as its main process,
  and a container cannot run the dynamically linked debug build `cargo test` links, so those cases need the static
  artifact `scripts/build.sh` writes and print one `SKIP` naming it when it is not there. `scripts/verify.sh` builds the
  artifact in its `build` phase before the controller cases; `cargo test` on a cold tree prints those `SKIP`s.
- **A Docker daemon.** A plain `runc` session's container has none; a Sysbox session's inner daemon is local to that
  container and answers `docker info` there, which is what puts a session's `scripts/verify.sh` in the full-gate shape.
  `scripts/check-static.sh` makes an empty-root `FROM scratch` container on the host daemon (ADR-0108), so a machine
  without one prints a `SKIP` where it used to measure.
