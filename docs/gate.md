# The gate

What `scripts/verify.sh` measures, in the order it measures it, and what each piece costs.
[Back to README](../README.md). The gate's rules and tiers are in [AGENTS.md](../AGENTS.md); this page is the map of
what it runs.

The numbers below are wall-clock from one run on the development host (8 cores, warm `target/`, `dist/` and the
product images already built) at commit `d0cc274`, 2026-11-28, whose last line was `verify: 2586 assertions, ok`.
They are one machine's, so read the shape: which item is expensive, and why. The **case names and counts** are this
tree's rather than that run's, because the deploy's cases were replaced after it (ADR-0134): a cost is that run's for a
case it measured, and a case that arrived later carries the spend its own body fixes — `case_deploy_upgrade`'s failed
poll is the script's twenty seconds. A cold worktree with an empty `target/`
adds the compile — the release build alone, from an empty `target/` in this tree, was 2 m 17 s, a second measurement
in this tree and not part of the run above — and a machine whose layer cache cannot answer the image cases' recipes
adds the image build.

## Three tiers, one set of facts

| Tier | Command | Who runs it | What it is |
| --- | --- | --- | --- |
| worker | `scripts/gate-quick.sh <binary>...` | an agent's own turn | `fmt`, `clippy`, `web` when `web/dist` is present, `cargo test --lib`, then only the integration binaries it was named |
| proof | `scripts/verify.sh` | the parent, at the end | the whole thing below, including the artifact |

`scripts/verify-in-container.sh` runs the *same* gate inside this repository's **project** image — `hs-holosmith:<digest>`
from `docker/Dockerfile`, the same image a session here runs (ADR-0126) — on the host's daemon; every argument and exit
status is `verify.sh`'s. `verify.sh --no-build` skips the two artifact
phases (the artifact must already be in `dist/`), `--keep` keeps the work dir of a green run. It skips the `web` phase
too: that phase writes the `web/dist` a `test` phase would assert against, while the artifact in `dist/` keeps the one it
was built from, and the serve phase compares the two — so rebuilding the app here would turn that comparison into a
verdict about the artifact rather than about the tree.

## Before the first phase

| Item | Cost | What it is |
| --- | --- | --- |
| cleanup + claim (`scripts/gate-cleanup.sh`) | under 1 s | kills what a *killed* run left behind, then writes `target/verify-run-<pid>/owner`, the marker every child of this run carries |
| `scripts/check-crate-set.sh` | under 1 s | is this repository's image vendored from this `Cargo.lock` and this `web/package-lock.json`? **exit 3** and one sentence per stale set when it is not — a stale image, not a code fix |

Both run ahead of the phases, and neither is counted as one.

## The phases, cheapest first

| Phase | Command | Cost | What it proves |
| --- | --- | --- | --- |
| `fmt` | `cargo fmt --check` | 1 s | the tree is formatted |
| `clippy` | `cargo clippy --all-targets -- -D warnings` | 29 s | no lint, and warnings are errors |
| `web` | `scripts/build-web.sh`, when `web/dist` is present and the run builds, and `SKIP` with the reason when either is not | ~3.4 s warm: the `scripts/build-web.sh` itself — `npm ci` only when its stamp is stale, then `npm test` and Vite | the app the `test` phase asserts was built by **this run** — `web/dist` is git-ignored, so a run that asked only whether one exists asserted whatever a previous run or a checkout someone promoted from left there. What it adds is that one `scripts/build-web.sh` and the `build` phase's own rewrite of `web/dist` moved earlier in the same run, and no recompile: `build.rs` reruns on that directory's mtime, and the `build` phase rewrote it anyway |
| `test` | `cargo test`, with `HOLOSMITH_REQUIRE_WEB=1` when `web/dist` is present | 351 s | 792 unit tests and 71 integration binaries, against a real daemon where one is there |
| `migrations` | `cargo test --test schema_previous` | 4 s | the previous release's schema is still a subset of this build's |
| `quick` | `case_gate_quick` | under 1 s — measured by hand on this host after ADR-0172, not by the run above, which recorded 14 s for the version of this case that ran the suite — plus one `scripts/build-web.sh` for each of the two runs of it that reach the phases, when `web/dist` is present | the worker gate's contract — its names, refusals, footer, the `web` phase's order — and one end-to-end run of it whose engine is a stand-in that records what each phase asked it (ADR-0172) |
| `summary` | `case_gate_summary` | under 1 s | this run's own last line in both shapes, the counts it is built from, the signal the mode is read from, and the honesty of the `SKIP` count — no daemon, no cargo, no artifact |
| `cleanup` | `case_gate_cleanup` | 6 s | the cleanup script's contract: the marker it kills by, the prefix it does not, the lock, and a registered checkout this host cannot see skipped rather than refused |
| `build` | `scripts/build.sh` | 80 s | `npm test`, the web build, the musl artifact, and `check-static.sh` (statically linked, empty `readelf -d`, plus the empty-root container run) |
| `embed` | `scripts/check-embed.sh` | 45 s | app present, app absent (placeholder), app required and absent (red) |
| `serve` | every case in `serve_cases` against `dist/<host-triple>/holosmith` | 619 s | the shipped artifact serves: the boot, the API, the event log, the container paths, every proxy, the deploy script's four modes |

A full green run on this host is therefore **1149 s, about nineteen minutes**: 405 s of source-level phases, 125 s
of artifact phases, and 619 s of `serve` — **over half of the gate is the serve phase** — and more than a third of that
phase is one case, `case_server_images` at 236 s, the one case that builds all three images. After it the phase is one
fact per case, and the longest of them is the sweeper's whole-minute floor (`case_idle_stop`, 66 s) (ADR-0115,
ADR-0126). That total is the run recorded above, which predates the `web` phase: that phase is one
`scripts/build-web.sh` — a few seconds on a warm tree, where its `npm ci` is stamp-guarded — and it leaves the `build`
phase's own Vite re-run ~1.2 s shorter. The 405 s of source-level phases is that run's too, and it includes the 14 s
`quick` spent in it running the lib suite; the `quick` row carries the hand measurement that replaced that spend, so a
timed run of this tree would land under that sum by about the difference and this page states no second total, because
no timed run has produced one.

The build phase ends with a check that the artifact's `git_tag` is *this tree's*; on a tree with an uncommitted change
it refuses (`git_tag e440b28 is not this tree (e440b28-dirty): re-run scripts/build.sh`). The gate is a fact about a
commit, and that is where it says so.

## Two shapes of run, and one of them says less

A session's container carries no Docker daemon (ADR-0105 D6, ADR-0106), so the same script measures less there — and
the last line is where it now says so. The mode is `HS_SESSION_ID`, the product's own signal for which session a
container is and the one `prompts/orchestrate.md` tells a session from a host by (ADR-0156 D1); a host has it unset.

| The run | Its last line |
| --- | --- |
| host | `verify: <n> assertions, ok` — byte for byte, whatever the counts are |
| session | `verify: <n> assertions, <k> checks named above as not measurable here by this gate's own cases: a session's container holds no Docker daemon, so this run is the daemon-free half and the tree is not proven` |

`<k>` is the number of `skip` calls this run made: the checks **this gate's own cases** named as not measurable, which is
what the sentence says — a phase's own skip (`--no-build`, a tree with no `web/dist`) prints its line through `skip_phase`
and is not counted, because a phase is not a case. Every case's skip is `skip` in `scripts/verify.sh`, which prints the
case's own line and appends one to a file in the work dir — a file because an append survives a command substitution, a
pipeline or a backgrounded case, where an increment would be lost. It is deliberately **not** every `SKIP` line in the
log: `cargo test`'s daemon-shaped binaries, `scripts/build.sh` and `phase_serve`'s own tally of its cases print lines of
their own, and this run keeps no log of its output to count them from — so the sentence names whose skips its number is,
rather than claiming the lines above it. The clause after the colon is a claim about the run, not a cause claimed for
each line: a counted skip is a case's whatever stopped it — no daemon, no python3, a socket path too long. The **exit
status is 0 in both shapes**: a `SKIP` measures nothing and is never a red gate. The `summary` phase asserts both
sentences word for word, that a session's withholds `ok` however its count reads, and that no case spells its skip with
the `printf` the helper replaced, apart from the three statements that are not a case's skip (ADR-0171 D2, D4).

What a session's run can **never** measure is the 26 serve-phase cases whose subject is a container, a session
network, an image, or a machine deployed in one; ADR-0171 D3 lists them by name with the guard each one skips at, and
says why handing a session a daemon stays refused. The rest of the phase depends on what its image carries: a case that
needs python3, `openssl`, `git` or `setsid` prints its own `SKIP` where the image has none of it — this repository's own
project recipe installs python3 for that reason, so a session here skips these 26 and a project whose image carries less
skips more. The same facts are also what
`cargo test`'s daemon-shaped integration binaries skip there, so the gap is at both layers. A session's proof of the
tree is therefore still `scripts/gate-quick.sh` over the binaries a change touched, plus the host's run of this gate.

## The serve phase: one booted artifact, 98 cases

The phase boots the shipped musl artifact on a random port with a temp config (`owner`, `max_live_sessions = 1`,
`backend = "stub"`, `idle_stop_min = 1`) and a temp data root, runs `serve_cases` in order, and
stops it on SIGTERM. The boot itself — the banner and the readiness wait — is under a second of the phase here; the
cases are the rest. Every request is a `/dev/tcp` fetch: no curl, no jq. Each case prints `ok <case>` only once it
passed, so the log names the check behind every verdict.

| Group | Cases measured | Cost | What it covers |
| --- | --- | --- | --- |
| boot and shell | 6 | under 1 s | `/api/health`, the schema version in the banner and the DB, both tables, the app shell, the 404 envelope |
| browser-facing guards | 7 | under 1 s | `bad_host`, `bad_origin`, `bad_client`, `bad_owner`, the pass, the loopback spelling, and `health` exempt |
| event log | 3 | ~6 s | the stream, a boot over a newer schema, and a snapshot |
| session lifecycle over HTTP | 23 | ~90 s | create/202/409/422, idempotence, list, detail, the session screen, a resume's refusals and an unknown id's, delete and what it keeps, stopped expiry, an idle stop by the sweeper, the drain, the cap's eviction by a create and by a resume, the cap's refusal, exit classification |
| pwa and machines | 6 | 18 s | the manifest, the icons, the shell and the cache-less worker an install needs (ADR-0163), `hosts`, forwarding, machine trust, the host registry whose screen retired (ADR-0160), a cross-machine read. There is no subscription store: Web Push retired with the turn it existed for (ADR-0147) |
| git and worktree | 11 | 13 s | a real repository: worktree and its refusals, changes, diffs, the screen, merge and its three strategies and guards, publish, backup, and a delete that keeps the work |
| docker backend | 9 | ~50 s | the preflight, the hardened `.git` mounts on a real daemon, an agent launch whose container's main process is the terminal's helper (`pty --protocol 1 -- pi …`), the terminal's recorded chunks, a pane on a real pty — typed bytes and the command they run, a resize read back with `stty size`, a reconnect's replay, two panes at two widths, and the pane a stopped session ends and a resume brings back (`case_terminal_pane`, ADR-0144) — a resume, reconcile and its orphan sweep, the isolation selftest |
| proxies | 6 | 12 s | key, MCP and egress proxies by their bytes (with a stand-in `openssl`), the Internet-access toggle on two real networks |
| doctor and disk | 5 | 22 s | `--quick`, the tool-key and `linear` findings, `--full`, the disk floor and the disk quota |
| images and builds | 9 | ~316 s | the two product images and this repository's own project image, each pinned fetch — the musl cross toolchain's and the base recipe's own npm install — classified as exit 4 rather than as a broken recipe, and the npm install a registry rejects still exit 1, a project's own image built by the first session that needs it and not rebuilt by the next two, a recipe that does not build leaving its tail on the row and its whole log on disk, the base image rebuilt when a session finds it absent, a build in the session's shape on a fixture project, the verb's own `docker run`, and the smoke run — `scripts/smoke.sh` — whose five arms include three synthetic session logs through its own `judge` and its recipe compared with the base image's |
| promotion and release | 2 | 22 s | the release tree's order and report, and a promotion pressed from the app: the route pair, the report it polls and the restart it survives |
| deploy and service | 11 | 37 s | the script's whole lifecycle, one case per mode — install (a machine of its own in a container, the unit booted by a `systemctl` stand-in), repair (nothing written, a fingerprint identical), upgrade (a candidate that never answers, then a real promotion, then a prune), rollback (the tree's own order and four refusals that write nothing), the three plans diffed byte for byte, the gate as a phase in front of the promotion, and the five-file `--ssh` copy — then the root refusal, `status`, `logs` and `uninstall` |

A `~` on a group's cost is a group whose case count moved since the run the figures were taken from, and whose spend
no later run has re-measured: ADR-0144 added the terminal cases, ADR-0147 removed the transcript's, and the counts
above are the list `scripts/verify.sh` runs today. Every unmarked cell is the run above's own.

### Where the time actually is

| Case | Cost | Why |
| --- | --- | --- |
| `case_server_images` | 236 s | the one case that empties all three image tags and builds them back: `holosmith image build --product` — the read and the build a deploy's images phase makes — builds `holosmith-proxy` and `holosmith-base` (the generic session image), this case builds this repository's own project image over the base, and then it asks each of the three a dozen container questions. Removing a tag is not what costs this: a removal leaves the layer cache intact, and a build pays only for the steps the cache cannot answer (ADR-0115) — and in this run the cache answered the base's own two `RUN`s and did not answer this repository's project image's, the musl cross-toolchain fetch among them taking about 100 s of the 236 s. A project's image is `FROM` the generic one, so a rebuilt base is every layer of this tree's recipe above it (ADR-0126) |
| `case_idle_stop` | 66 s | `idle_stop_min` is whole minutes, so the sweeper is measured at its one-minute floor rather than behind a knob |
| `case_base_image_lazy` | 45 s | `holosmith-base` removed, then put back by a session in a project with no recipe: the base's own two `RUN`s are network work whenever the cache cannot answer them, and in this run they re-ran — about 11 s of it — and the create that asked for the image is the rest |
| `case_deploy_upgrade` | a container boot, the script's fixed 20 s poll, and three runs | a machine serving in a container, a candidate whose first start never answers so `current` goes back after exactly one switch-back and one more poll; then a real promotion and its prune, a re-tag with different bytes refused, and an image build that cannot reach musl.cc answering 4 |
| `case_deploy_with_gate` | seventeen runs on one machine, no container | the gate as a phase: the nine statuses answered by a stand-in that records its argv, cwd and environment, the two red lines a refused report names — a failing assertion with its detail, and a test's panic in a log with no `FAIL ` line (ADR-0166) — `df` below the floor and a stale `--commit` refusing before the gate runs, every ending's report parsed by python3, and the report sampled while it is written |
| `case_forward` | 17 s | two boots: a hub forwarding to a server |
| `case_disk_quota` | 15 s | the soft limit measured on a real worktree |
| `case_project_image` | 14 s | a project's first session builds `hs-<project>:<digest>`, and the next two find it current |
| `case_deploy_install` | one container boot, ten phases | the artifact run as a machine of its own in a container, with real `install`, `chmod` and `openssl` children and a `systemctl` stand-in that parses the unit it booted |
| `case_internet_toggle` | 11 s | the Internet-access toggle, on two real networks compared by endpoint count |
| `case_stopped_expiry`, `case_reconcile_orphans` | 10 s each | an aged row swept; containers and networks swept |
| `case_terminal_pane` | 19 s | one session, five panes and an image built from the base: that layer is cached here, and the four container starts (create, evict, resume, version) are the rest |
| `case_project_image_failure` | 9 s | a recipe whose `RUN` exits non-zero, leaving its tail on the row and its whole log on disk |

Everything else is at or under 8 s, and most of the `serve` cases are at or under 1 s — they are HTTP and file facts
about an artifact that is already running.

The gate no longer compiles this tree in a container, and the rule the arrangement rests on is unchanged: nothing is
fetched at a session's build time — every crate and every npm package comes from the image the session was started from
— because a session runs what its image installed and cached when the image was built, and an allow-list entry is a
host, not a compiler. What a session can build with is therefore its **project's** image's business and not the gate's:
this repository's is `hs-holosmith:<digest>` over `docker/Dockerfile`, and `case_server_images` is where the gate builds
it — from the project's own recipe, by the same `docker build` a session's first start runs (ADR-0126). So what the gate
measures is the **shape** a session's build runs in, on a fixture project, and a project's build inside its own image —
this one's included — is that project's own CI's business (ADR-0131), with `holosmith image run <project> -- <cmd>`
giving that CI the same shape as one command.

The shape has one case, `case_session_build` (ADR-0128): its subject image is a **fixture project**
— a recipe `FROM` the base image plus a `COPY` of a recorded npm cache, so it carries node and no compiler — and its
four facts are the session's shape rather than this tree's toolchain: a build as the invoking uid, `--network none`, a
cache read-only for that uid while npm's log land is `/tmp`, and npm's own sentence for a package the image does not
hold. It costs seconds, because the layer its `COPY` makes is cached and nothing is fetched at case time.

`case_image_run` is the verb's own case, and it is separate on purpose: `holosmith image run <project> -- <cmd>`
runs one command in that same shape, and `case_session_build` may not use the verb it partly exists to justify
(ADR-0130). Its subject is the `docker run` line the verb prints, the exit status it hands back, and the identity and
working directory the line names.

Three of the images group's cases are the **lazy** half (ADR-0124): `case_project_image` makes a project carry a
`docker/Dockerfile` and lets its first session build `hs-<project>:<digest>`, `case_project_image_failure` gives one a
`RUN` that exits non-zero, and `case_base_image_lazy` removes `holosmith-base` and lets a session in a project with no
recipe put it back. A fixture project's build is one `COPY` over the base `case_server_images` just built, so the layer
cache answers it; `case_base_image_lazy` is the other shape, because the base it removes is the one whose `RUN`s fetch
from `apt` and from npm, and those are rebuilt whenever the cache cannot answer them. They are the only cases that
measure a `docker build` this program started *on a session's behalf* rather than as a deploy step.

## What a case needs, and what a SKIP means

A `SKIP` with its reason is a fact about *this machine*, never a defect in the tree: the case measured nothing, and its
`ok` line is withheld, so the run's last line counts them; the table below says what each one needs. How many cases the
phase holds is said once, in the heading above the group table, and is not restated here.

| Needs | Which cases |
| --- | --- |
| nothing beyond the artifact | the boot, guard, event-log, session-lifecycle, git and deploy cases — this is the cheap majority |
| a Docker daemon | the container, isolation, image and build cases, the session's terminal with a pane on it, five of the seven deploy cases in their container, and `case_docker_preflight` |
| `$HOLOSMITH_TEST_IMAGE` (default `pi-agent:local`) | the mount and reconcile cases, the two terminal cases (which build a stand-in `pi` over it), and the five deploy cases that boot a machine in a container |
| python3 | the cases that read a database or speak a socket by hand, `case_terminal_pane` (the pane's WebSocket), and `case_web_update` (it needs `free_port`) |
| a network for one pinned base | the two product images and the project image: a host that cannot fetch is red here, not quiet |
| a path short enough for `AF_UNIX` | `case_web_update`, whose drain socket is under the checkout, and `case_deploy_ssh` and `case_deploy_with_gate`, whose own sockets are under `$WORK`: each prints `SKIP … the socket path is <n> bytes and AF_UNIX caps one at 107` rather than failing. The five other deploy cases bind inside a container, where the tree is mounted a second time at a short path (`deploy_short_tree`) |

## Four traps, in the order they bite

1. **`--no-build` measures whatever is already in `dist/`.** The `serve` cases are facts about that file — the deploy
   cases install it, switch to it, and read its `version --json` — so an artifact built before the newest migration
   reports one schema while the database records another, and cases fail about the artifact rather than about the tree.
   The full gate's phase order is `test` then `build`, which is what keeps a green run honest; a `--no-build` run after
   a migration is repaired by `scripts/build.sh` by hand, not by a code change.
2. **The build phase is red on a dirty tree** — by design: the artifact's `git_tag` must be this tree's, and a
   `-dirty` describe is not.
3. **The deploy cases want a container, not a daemon-facing boot.** A run's unit has to be the one the account's user
   manager loads, which needs a `/etc/passwd` whose home is inside a scratch tree, so five of the seven run the artifact
   as a machine of its own in a container — `SKIP` on a host with no daemon or no `$HOLOSMITH_TEST_IMAGE`, and each
   `SKIP` sentence names which. Their tree must also be a path the daemon can see: theirs is under `target/`, never a
   `mktemp -d` under a tmpfs `/tmp`, which the daemon turns into an empty root-owned directory.
4. **A deep checkout path costs `case_web_update`, the one case that binds a socket under it.** This run's path was
   128 bytes at `target/verify-web-<pid>/data/run/drain.sock`, against `AF_UNIX`'s cap of 107, so it printed the `SKIP`
   above and the route pair was not measured here. The deploy cases are unaffected: `case_deploy_with_gate` and
   `case_deploy_ssh` put their own sockets under `$WORK`, and the five that boot a machine do it in a **container**,
   where the tree is mounted a second time at `deploy_short_tree` — a mount source must be the path the daemon can see,
   and the name inside the container can be short.

## Re-measuring

The gate prints no timings of its own, so time it from outside: prefix every line with the epoch and read the deltas
between `ok case_<name>` and the phase marks. Do not hold the call open for the whole run — start it detached, write to
`target/verify-timed.log`, and poll the file.

```bash
scripts/verify.sh 2>&1 | while IFS= read -r line; do printf '%s %s\n' "$(date +%s)" "$line"; done \
  > target/verify-timed.log
```

Nothing in that block puts a toolchain on `PATH`: a host needs rustc 1.100.0 there before the `build` phase
(`AGENTS.md`'s prerequisites), and the musl cross linker resolves itself — `PATH`, then the tree's `toolchains/`, then
the pinned fetch (ADR-0120).

A run stopped by a red case measures only the phases and cases before it, so nothing it prints is a substitute for one
whole green run's tables.
