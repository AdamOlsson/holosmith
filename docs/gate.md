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

## Three suites, one set of facts

| Suite | Command | Who runs it | What it is |
| --- | --- | --- | --- |
| worker | `scripts/gate-quick.sh <binary>...` | an agent's own turn | `fmt`, `clippy`, `web` when `web/dist` is present, `cargo test --lib`, then only the integration binaries it was named |
| proof | `scripts/verify.sh` | the parent, at the end | the whole thing below, including the artifact |
| promotion | `scripts/verify-in-container.sh [args]` | a promotion | the proof, run in this repository's project image on the host's daemon |

`scripts/verify-in-container.sh` runs the *same* gate inside this repository's **project** image — `hs-holosmith:<digest>`
from `docker/Dockerfile`, the same image a session here runs (ADR-0126) — on the host's daemon; every argument and exit
status is `verify.sh`'s. `verify.sh --no-build` skips the two artifact
phases (the artifact must already be in `dist/`), `--keep` keeps the work dir of a green run. It skips the `web` phase
too: that phase writes the `web/dist` a `test` phase would assert against, while the artifact in `dist/` keeps the one it
was built from, and the serve phase compares the two — so rebuilding the app here would turn that comparison into a
verdict about the artifact rather than about the tree.

`--case <name>` (repeatable) and `--phase <name>` run a **selection** instead: the phases those cases belong to, plus
the two artifact phases when one of them is a serve case, with every phase the selection does not reach printing one
`SKIP <phase>:` line that names it rather than a phase mark. `--list` prints the selection's vocabulary — one
`<phase> <case> <tier>` line per case, where the tier names what measuring the case needs: `sandbox` needs no Docker
daemon, `daemon` needs a reachable one because its subject is a container, a session network, an image or a machine
deployed in one, and `network` is a `daemon` case whose measurement builds an image and so needs the pinned source that
build fetches (ADR-0179). Those are the gate's three answers to one question, and a name that is neither a case nor a
phase exits 2 with the names, before the run claims anything. A selected run is a smaller run and its two last lines say
so; "Three shapes of run"
below is what that means, and why it is never the proof.

## Before the first phase

| Item | Cost | What it is |
| --- | --- | --- |
| cleanup + claim (`scripts/gate-cleanup.sh`) | under 1 s | kills what a *killed* run left behind, then writes `target/verify-run-<pid>/owner`, the marker every child of this run carries |
| `scripts/check-crate-set.sh` | under 1 s | is this repository's image vendored from this `Cargo.lock` and this `web/package-lock.json`? **exit 3** and one sentence per stale set when it is not — a stale image, not a code fix |

Both run ahead of the phases, and neither is counted as one.

The same question is asked before a gate is spawned at all: `scripts/deploy.sh --check` composes this tree's project
image tag, and — only when that image is already on the daemon — runs `scripts/check-crate-set.sh` inside it with the
tree mounted read-only, answering **3** or nothing. `POST /api/update` runs it on the press (ADR-0187), which is how a
candidate that cannot be verified on this machine is answered instead of costing a job's opening seconds; the gate's
own precondition above is unchanged, and it is the one a promotion's run still meets.

## The phases, cheapest first

| Phase | Command | Cost | What it proves |
| --- | --- | --- | --- |
| `fmt` | `cargo fmt --check` | 1 s | the tree is formatted |
| `clippy` | `cargo clippy --all-targets -- -D warnings` | 29 s | no lint, and warnings are errors |
| `web` | `scripts/build-web.sh`, when `web/dist` is present and the run builds, and `SKIP` with the reason when either is not | ~3.4 s warm: the `scripts/build-web.sh` itself — `npm ci` only when its stamp is stale, then `npm test` and Vite | the app the `test` phase asserts was built by **this run** — `web/dist` is git-ignored, so a run that asked only whether one exists asserted whatever a previous run or a checkout someone promoted from left there. What it adds is that one `scripts/build-web.sh` and the `build` phase's own rewrite of `web/dist` moved earlier in the same run, and no recompile: `build.rs` reruns on that directory's mtime, and the `build` phase rewrote it anyway |
| `test` | `cargo test`, with `HOLOSMITH_REQUIRE_WEB=1` when `web/dist` is present | 351 s | 675 unit tests and 61 integration binaries, against a real daemon where one is there |
| `migrations` | `cargo test --test schema_previous` | 4 s | the previous release's schema is still a subset of this build's |
| `quick` | `case_gate_quick` | under 1 s — measured by hand on this host after ADR-0172, not by the run above, which recorded 14 s for the version of this case that ran the suite — plus one `scripts/build-web.sh` for each of the two runs of it that reach the phases, when `web/dist` is present | the worker gate's contract — its names, refusals, footer, the `web` phase's order — and one end-to-end run of it whose engine is a stand-in that records what each phase asked it (ADR-0172) |
| `summary` | `case_gate_summary` | about 1.6 s — measured by hand on this host, by running that phase alone, 0.3 s of it the build-site needle: this script, a copy of it with a build appended, and five fixtures | this run's own last line in every shape, the sentence a selected run prints above it, the counts it is built from, the signal the mode is read from, the honesty of the `SKIP` count, and every `image build`/`image run` in the script accounted for as a build through `run_build` or a marked direct read, with the floor on the ones that go through the helper (ADR-0167) — no daemon, no cargo, no artifact |
| `wrapper` | `case_gate_wrapper` | under 1 s — measured by hand on this host, by running that case alone | `scripts/verify-in-container.sh`'s own contract, which nothing else measured (ADR-0174): every argument forwarded to the inner gate and three exit statuses — 0, 1 and 4 — handed back unchanged, the `docker run` it composes asserted flag by flag against a stand-in daemon (the socket's own gid, the tree and its git paths at their own absolute paths, the work root both namespaces name, `/etc/group`, the endpoint either mounted or named), both branches the image is decided by (a named image taken as it is, and this tree's own tag composed through `scripts/project-image.sh` and built, with the build's argv asserted), and the eight refusals that end as 2. What it does **not** measure is what those flags produce — a promotion's measurement — and that is stated where the case is |
| `cleanup` | `case_gate_cleanup` | 6 s | the cleanup script's contract: the marker it kills by, the prefix it does not, the lock and the root it is taken under — the repository's where that `target/` can be created, the calling worktree's own where it cannot — and a registered checkout this host cannot see skipped rather than refused |
| `selection` | `case_gate_selection` | about 11 s — measured by hand on this host, not by the run above, three of its nested runs reaching the `summary` phase and each paying that case's build-site needle | the selection itself (ADR-0173, ADR-0177): `--list` against the script's own `case_*` functions, the tier its third column states against the case bodies that answer it, the three refusals that name what it accepts, and the two lines a selected run ends with — measured by running this script's own cases through it, which is why a filtered run's footer and its `SKIP <phase>:` lines are facts rather than text |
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
`quick` spent in it running the lib suite. Three of the rows are hand measurements of phases that run did not have in the
shape they have now — `quick`'s, which replaced the suite it used to run, `selection`'s eleven seconds, and `wrapper`'s,
which that run did not have at all — so a timed run of this tree would land within a couple of seconds of that sum, one
phase's spend removed and another's added, and this page states no second total, because no timed run has produced one.

The build phase ends with a check that the artifact's `git_tag` is *this tree's*; on a tree with an uncommitted change
it refuses (`git_tag e440b28 is not this tree (e440b28-dirty): re-run scripts/build.sh`). The gate is a fact about a
commit, and that is where it says so.

## Three shapes of run, and two of them say less

Three shapes of **claim** — every phase, a session's, and a selection's, which is smaller than both — and **four last
lines**, because a selected run ends in the host's shape or in the session's. A run's last line is the field a reader, a
poller and `case_gate_summary` take the verdict from, and it is a function of **two independent facts**: where the run is
(ADR-0171) and whether it was selected (ADR-0173). One sentence per dimension, and never a second way to say "partially
proven".

| The run | Its last line |
| --- | --- |
| host, every phase | `verify: <n> assertions, ok` — byte for byte, whatever the counts are |
| session, every phase | `verify: <n> assertions, <u> checks named above as not measurable here by this gate's own cases: a session's container holds no Docker daemon, so this run is the daemon-free half and the tree is not proven` |
| host, selected | `verify: <n> assertions over <k> of <m> cases, ok` |
| session, selected | `verify: <n> assertions over <k> of <m> cases, <u> checks named above as not measurable here by this gate's own cases: a session's container holds no Docker daemon, so this run is the daemon-free half and the tree is not proven` |

The daemon is ADR-0171's dimension. A session's container carries no Docker daemon (ADR-0105 D6, ADR-0106), so the same
script measures less there — and the last line is where it says so. The mode is `HS_SESSION_ID`, the product's own
signal for which session a container is and the one `prompts/orchestrate.md` tells a session from a host by (ADR-0156
D1); a host has it unset.

`<u>` is the number of `skip` calls this run made: the checks **this gate's own cases** named as not measurable, which is
what the sentence says — a phase's own skip (`--no-build`, a tree with no `web/dist`) prints its line through `skip_phase`
and is not counted, because a phase is not a case. Every case's skip is `skip` in `scripts/verify.sh`, which prints the
case's own line and appends one to a file in the work dir — a file because an append survives a command substitution, a
pipeline or a backgrounded case, where an increment would be lost. It is deliberately **not** every `SKIP` line in the
log: `cargo test`'s daemon-shaped binaries, `scripts/build.sh` and `phase_serve`'s own tally of its cases print lines of
their own, and this run keeps no log of its output to count them from — so the sentence names whose skips its number is,
rather than claiming the lines above it. The clause after the colon is a claim about the run, not a cause claimed for
each line: a counted skip is a case's whatever stopped it — no daemon, no python3, a socket path too long. The **exit
status is 0 in every shape**: a `SKIP` measures nothing and is never a red gate. The `summary` phase asserts every
sentence word for word, that a session's withholds `ok` however its count reads, that no case spells its skip with the
`printf` the helper replaced, apart from the three statements that are not a case's skip, and that every `image build` and
`image run` in the script is `run_build`'s or a direct read carrying a `# build-status:` line (ADR-0167 D3, ADR-0171 D2,
D4).

What a session's run can **never** measure is the 20 serve-phase cases whose subject is a container, a session
network, an image, or a machine deployed in one; ADR-0171 D3 lists them by name with the guard each one skips at, and
it says why handing a session a daemon stays refused. That number was 26 and is 20 because six cases moved down a tier
(ADR-0188): a case whose subject is bookkeeping *around* containers — a row, a git name, a ledger's call — is
measured by a stand-in for the `docker` CLI (five of them) or, for `case_disk_quota`, by a stub backend, the `du`
stand-in and the two columns a launch would have written; only a case that needs a container to **run** stays here. `--list`'s
third column says the same thing one case at a time — `daemon` and `network` are a session's `SKIP`, three of the
`network` ones on top of the daemon, because their build's source has to answer — which is where a refusal's reader
gets it (ADR-0177, ADR-0179). The rest of the phase depends on what its image carries: a case that needs python3,
`openssl`, `git` or `setsid` prints its own `SKIP` where the image has none of it — this repository's own project
recipe installs python3 for that reason, so a session here skips these 20 and a project whose image carries less skips
more. The same facts are also what `cargo test`'s daemon-shaped integration binaries skip there, so the gap is at both
layers. A session's proof of the tree is therefore still `scripts/gate-quick.sh` over the binaries a change touched,
plus the host's run of this gate.

### The selected shape, and what it may never claim

`--case <name>` (repeatable) and `--phase <name>` make a run that is not every phase and not every case. It is a smaller
run, `ok` on it is a true claim about what it ran, and it is never the proof — so it spends **two** lines, and the last
one still fits `case_gate_summary` and `tail -n 1`:

```text
verify: --case case_health selected 1 of <m> cases, and every phase printed as SKIP above did not run
verify: <n> assertions over 1 of <m> cases, ok
```

The sentence above the last line is `gate_not_run`'s, and only a selected run prints it: the selection's own words, the
cases it dispatched, and the cases the gate has — `<m>` derived from the same list `--list` prints, never a number
written down in a document or a comment. `verify: <n> assertions, ok` and `verify: <n> assertions over <k> of <m> cases,
ok` cannot be confused, so the sentinel `prompts/orchestrate.md` polls for still answers only a run that measured every
phase of the tree a host can measure. A session's selected run adds the same `over <k> of <m> cases` clause to the
sentence it already had and stays without `ok`: a selection never turns that word on.

What a selection reaches is one rule per kind, and the gate's own case asserts both arms:

* a **case**-shaped selection reaches the phases its cases belong to, plus the two artifact phases when one of them is a
  serve case — those cases are facts about `dist/<host-triple>/holosmith`, so they are worthless against an artifact this
  tree did not build. Every other phase prints one `SKIP <phase>: --case <name> names cases and not this phase, so this
  phase did not run`, in the shape `--no-build` already used;
* a **phase**-shaped selection reaches the phase it names and what that phase needs first: `test` asserts the app the
  `web` phase built, and `serve` is facts about the artifact the two artifact phases write. Its `SKIP` lines say
  `--phase <name> names one phase and what that phase needs first`.

`fmt` and `clippy` are reached by neither: they are tree-wide, and a case re-run because it failed is not a fact about
the tree's formatting. A caller who wants them alone says `--phase fmt`. Naming a case and a phase in one run is misuse
(exit 2), as is `--list` with a selection, `--phase` twice, and a flag whose name is missing.

**One case alone measures only what it can set up itself.** The serve phase's cases were written as one sequence — a
later case reads the session, the worktree or the row an earlier one left — so a selection replays them in the order
`serve_cases` lists them, not in the order the flags were typed, and a case that depends on an earlier one needs both
named. That is why a refused promotion's replay names **one** thing — the case that failed, or the phase whose own
command did — re-run where the state it needs is whatever the gate rebuilds.

### Where a selection came from

A refused promotion used to cost the whole gate twice: nineteen minutes to learn the name of one assertion out of a log
of fourteen thousand lines, and nineteen more to believe the fix. The report is where the cheap half of the answer
belongs. `scripts/deploy.sh`'s gate phase derives the case from the gate's own `FAIL <case>/<assertion>` line and
appends one sentence to the refusal it records — the report's `detail`, which is what the app's update screen polls
(ADR-0166, ADR-0173):

```text
… The gate's own line is: FAIL case_health/status expected '200', got '404'. To re-run just that case, in the
candidate tree: cd '/srv/holosmith-src' && scripts/verify-in-container.sh --case case_health
```

The clause names `scripts/verify-in-container.sh`, because that is the script the promotion ran: `scripts/verify.sh`'s
`build` phase refuses a rustc that is not `pins/rust.txt`'s, and the wrapper is what runs the gate in this repository's
project image. It parses no argument of its own, so the flag reaches the gate unchanged. Two spellings come out of it,
because the gate's own red line names one of two things: a case, and `--case`'s replay of it; or a **phase**, which is the
shape a `cargo test` that failed writes — `FAIL test/failed cargo test exited non-zero` — and which is re-run by
`--phase test`, since `--case test` would be a command the gate refuses. Which of the two a line's first word is, is the
gate's answer and not a list kept in `scripts/deploy.sh`: `--list` prints the phase of every case it prints, and the
phases that are a command and no case (`fmt`, `clippy`, `web`, `test`, `migrations`, `build`, `embed`) are the ones the
gate's own phase refusal names.

A red line that names neither — a test's panic, which is what a gate that printed no `FAIL` line still says, and a
`FAIL <label>/no_cors` line, whose label is the answer's rather than a case's — gets the sentence that says so instead of
an invented name, and so does a line whose vocabulary the candidate tree cannot answer for; a gate that printed no red
line at all gets neither, because the refusal it records already points at the log. `gate.failure` stays the gate's line
verbatim: the replay is this run's prose, and the field a phone reads beside it is the gate's.

**The gate's `SKIP ` lines are quoted the same way, beside the count that was made of them.** A count says a case
measured nothing and never which: `gate.skipped` carries those lines verbatim and in the gate's order, and `[]` when the
gate skipped nothing, so a promotion read on a phone names the cases that did not measure without the log (ADR-0178).
`gate.skips` and the sentence's clause are unchanged — a reader that parses no array loses nothing.

**That command is a host's, and a session cannot run it.** `scripts/verify-in-container.sh` is what a promotion runs, so
it is the right spelling for the machine that will re-run the case there — and it refuses with exit 2 in a session's
container, which has no Docker daemon to hand a gate (ADR-0105 D6, ADR-0171). A case whose subject is a container, a
network, an image or a deployed machine is a **host's** measurement whatever command is printed for it, so the sentence
kept the wrapper's and the report learned a second spelling (ADR-0177): `gate.repair` also carries `tree_replay`,
`cd '<tree>' && scripts/verify.sh --case <case>` — the gate's own selection, which needs no daemon — and `tier`, the
gate's answer to which of the two belongs to the case. Both come from the candidate tree's `--list`, which prints the
tier as its third column; a checkout too old to print one, and a phase the list does not carry (`test` and the six
other commands), leave the tier `null` and still get their tree command, because that is the spelling a session can
run either way. Nothing here lists the daemon-shaped cases: the gate that skips one is the gate that says so.

**The same derivation is the report's structured half.** `gate.repair` names the class the refusal belongs to — a
`tree fact` a session can repair, a `host fact` that a re-run settles, `machine state` this machine's own image or setup
is, or `unattributed` when the gate named nothing a reader can act on — and carries the case, its tier, the two
commands that re-run it and, for the exit-3 stale crate set, the one verb (`holosmith image build holosmith --force`).
It is `null` for a verified gate and for a run whose gate never ran, and it is derived from the ending, the exit code and
the red line, never from a second read of the log. The app draws it: a session's issue as a copy-ready title and body —
with the replay command the class's actor can actually run, the tree's for a `sandbox` case and the wrapper's for a
`daemon` or `network` one
tier — a host's sentence, or the one command with what running it does (ADR-0175, ADR-0177).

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
| event log | 2 | ~6 s | the stream, and a boot over a newer schema |
| session lifecycle over HTTP | 24 | ~90 s | create/202/409/422, idempotence, list, detail, the session screen, a resume's refusals and an unknown id's, delete and the record it keeps, stopped expiry, an idle stop by the sweeper, the drain, the cap's eviction by a create and by a resume, the cap's refusal, exit classification, and the app's New project press — a project on `master` holding its own `holosmith.toml`, `409` on a second press, the list that offers it, and a create in it (`case_project_create`) |
| pwa and machines | 6 | 18 s | the manifest, the icons, the shell and the cache-less worker an install needs (ADR-0163), `hosts`, forwarding, machine trust, the host registry whose screen retired (ADR-0160), a cross-machine read. There is no subscription store: Web Push retired with the turn it existed for (ADR-0147) |
| git and worktree | 11 | 13 s | a real repository: worktree and its refusals, changes, diffs, the screen, merge and its three strategies and guards, publish, backup, and a delete that takes everything the session named |
| docker backend | 9 | ~50 s | the preflight, the hardened `.git` mounts on a real daemon, an agent launch whose container's main process is the terminal's helper (`pty --protocol 1 -- pi …`), the terminal's recorded chunks, a pane on a real pty — typed bytes and the command they run, a resize read back with `stty size`, a reconnect's replay, a resume from the seq a pane drew, two panes at two widths, and the pane a stopped session ends and a resume brings back (`case_terminal_pane`, ADR-0144) — a resume, reconcile and its orphan sweep, the isolation selftest |
| proxies | 6 | 12 s | key, MCP and egress proxies by their bytes (with a stand-in `openssl`), the Internet-access toggle on two real networks |
| doctor and disk | 5 | 22 s | `--quick`, the tool-key and `linear` findings, `--full`, the disk floor and the disk quota |
| images and builds | 10 | ~316 s | the two product images and this repository's own project image, each pinned fetch — the musl cross toolchain's and the base recipe's own npm install — classified as exit 4 rather than as a broken recipe, and the npm install a registry rejects still exit 1, a project's own image built by the first session that needs it and not rebuilt by the next two, a recipe that does not build leaving its tail on the row and its whole log on disk, the base image rebuilt when a session finds it absent — and that create's failed build classified on the row, so a registry that did not answer ends the run `UNREACHABLE` and a pin the registry does not have still fails the case — a build in the session's shape on a fixture project, the verb's own `docker run`, and the smoke run — `scripts/smoke.sh` — whose five arms include three synthetic session logs through its own `judge` and its recipe compared with the base image's |
| promotion and release | 2 | 22 s | the release tree's order and report, and a promotion pressed from the app: the route pair, the report it polls, the restart it survives, a refused press whose report carries the class, the case and the replay command, and a hub answering a press as a hub |
| deploy and service | 12 | ~37 s | the script's whole lifecycle, one case per mode — install (a machine of its own in a container, the unit booted by a `systemctl` stand-in), repair (nothing written, a fingerprint identical), upgrade (a candidate that never answers, then a real promotion, then a prune), rollback (the tree's own order and four refusals that write nothing), the three plans diffed byte for byte, the gate as a phase in front of the promotion, the file a switch back would restart the previous release on refused at the preflight, and the five-file `--ssh` copy — then the root refusal, `status`, `logs` and `uninstall` |

A `~` on a group's cost is a group whose case count moved since the run the figures were taken from, and whose spend
no later run has re-measured: ADR-0144 added the terminal cases, ADR-0147 removed the transcript's, and the counts
above are the list `scripts/verify.sh` runs today. Every unmarked cell is the run above's own.

### A gate boot is another machine

Every `serve` this phase starts — and every other phase's, `case_doctor_full`'s and `case_status`'s own included — is
booted with `container_prefix` and `network_prefix` set to the gate's `gate_` (ADR-0186), the way `scripts/smoke.sh`
boots its own run with `smoke_`. So the session containers, the session networks, the three proxies and the self-test's
probe network are the run's: `gate_s_<id>`, `gate_agents_<id>`, `gate_hs_egress`/`gate_hs_key`/`gate_hs_mcp`, and
`gate_holosmith-selftest`. **A gate run on a machine that is serving therefore leaves that machine's `hs_egress`,
`hs_key` and `hs_mcp` alone** — they are names no boot here composes — and the run sweeps its own, at its start and in
its `EXIT` trap, so a green run leaves nothing of its own on the machine either.

Two names a case has to read or take away are still the machine's, and the cases say so rather than taking them:

- **the product image tags.** Four cases assert an absent tag, and a container of the machine's pins the tag it was built
  from — `docker image rm` refuses while one exists, running or stopped — so `tag_held_by <image>` is what all four ask
  first (`case_server_images`, `case_project_image`, `case_project_image_failure`, `case_base_image_lazy`). A serving
  machine's proxies hold `holosmith-proxy:<version>`; a live session in a project **without** a recipe holds
  `holosmith-base:<version>`, and one in this project holds the project tag. Each case prints one `SKIP` per held tag
  naming the container that holds it, and their other arms run. The build sentence is then stated from the tags the case
  actually made absent: it must name every one of them, and `no image needed building` is accepted only when it made none
  absent — a held tag is *pinned*, not necessarily *current* (the labels decide that, and a promotion gates a candidate
  tree whose labels differ from the running release's), so that arm reads the sentence as `built 2 images: …` or
  `built 1 image: <the one removed>` rather than predicting the no-op.
- **the `egress` network.** `uninstall`'s third step removes it, and a serving machine's proxies are attached to it, so
  the step refuses — `uninstall: network: failed: … a container is still attached` — and stops the report there.
  `case_uninstall` measures that refusal, the network still there with the **same endpoint ids** attached, and the
  `resume` line a failed step prints; the one arm it then skips is `--purge --force`, whose data step is behind the
  network step. On a machine with nothing of the machine's attached the network is removed and put back, as it always
  was.

`case_smoke`'s fifth arm keeps its sentinel honest the same way: a machine that already has the three proxies has their
**ids** compared before and after the run, and only the stand-ins the case made itself are removed — by id, recorded
where they were created and removed by `cleanup` too, so a `fail` in between cannot leave three containers under the
machine's names for the next run to mistake for the machine's.

### Where the time actually is

| Case | Cost | Why |
| --- | --- | --- |
| `case_server_images` | 236 s | the one case that empties all three image tags and builds them back: `holosmith image build --product` — the read and the build a deploy's images phase makes — builds `holosmith-proxy` and `holosmith-base` (the generic session image), this case builds this repository's own project image over the base, and then it asks each of the three a dozen container questions. Removing a tag is not what costs this: a removal leaves the layer cache intact, and a build pays only for the steps the cache cannot answer (ADR-0115) — and in this run the cache answered the base's own two `RUN`s and did not answer this repository's project image's, the musl cross-toolchain fetch among them taking about 100 s of the 236 s. A project's image is `FROM` the generic one, so a rebuilt base is every layer of this tree's recipe above it (ADR-0126) |
| `case_idle_stop` | 66 s | `idle_stop_min` is whole minutes, so the sweeper is measured at its one-minute floor rather than behind a knob |
| `case_base_image_lazy` | 45 s | `holosmith-base` removed, then put back by a session in a project with no recipe: the base's own two `RUN`s are network work whenever the cache cannot answer them, and in this run they re-ran — about 11 s of it — and the create that asked for the image is the rest |
| `case_deploy_upgrade` | a container boot, the script's fixed 20 s poll, and three runs | a machine serving in a container, a candidate whose first start never answers so `current` goes back after exactly one switch-back and one more poll; then a real promotion and its prune, a re-tag with different bytes refused, and an image build that cannot reach musl.cc answering 4 |
| `case_deploy_with_gate` | thirty runs on one machine, no container | the gate as a phase: the nine statuses answered by a stand-in that records its argv, cwd and environment, the red lines a refused report names — a failing assertion with its detail, a test's panic in a log with no `FAIL ` line (ADR-0166), a phase's line and the replay each one earns, and a line naming neither a case nor a phase — `df` below the floor and a stale `--commit` refusing before the gate runs, every ending's report parsed by python3, the report sampled while it is written, and seven `scripts/deploy.sh --check` arms over a stand-in `docker` of their own: the tag it inspects, the `docker run` argv, `3` with the exit-3 sentence on stderr and nothing on stdout (plus `--verbose`'s line for the check's own), the `0`/`125`/`127` endings that must not refuse, and a run's flag beside it answering 2 with nothing written (ADR-0187) |
| `case_forward` | 17 s | two boots: a hub forwarding to a server |
| `case_disk_quota` | 15 s | the soft limit measured on a real worktree |
| `case_project_image` | 14 s | a project's first session builds `hs-<project>:<digest>`, and the next two find it current |
| `case_deploy_install` | one container boot, ten phases | the artifact run as a machine of its own in a container, with real `install`, `chmod` and `openssl` children and a `systemctl` stand-in that parses the unit it booted |
| `case_internet_toggle` | 11 s | the Internet-access toggle, on two real networks compared by endpoint count |
| `case_stopped_expiry`, `case_reconcile_orphans` | 10 s each | an aged row swept; containers and networks swept |
| `case_terminal_pane` | 19 s | one session, six panes and an image built from the base: that layer is cached here, and the four container starts (create, evict, resume, version) are the rest |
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

`case_project_file` is the group's one case that needs no daemon at all (ADR-0189): three projects and two recipes' bytes,
arranged so that one project's `holosmith.toml` naming the *other* path must carry the tag the file's bytes give and not
the default's — the comparison is between two tags `doctor --quick` prints, never a digest composed in shell — plus the
`dockerfile` that names nothing (the base image) and a key this build does not have (the file's own sentence with its
position).

Three of the images group's cases are the **lazy** half (ADR-0124): `case_project_image` makes a project carry a
`docker/Dockerfile` and lets its first session build `hs-<project>:<digest>`, `case_project_image_failure` gives one a
`RUN` that exits non-zero, and `case_base_image_lazy` removes `holosmith-base` and lets a session in a project with no
recipe put it back — then reads the class a create's *failed* build leaves on its row, twice, under the stand-in whose
build prints a registry's answer (`ETARGET` fails the case, `EAI_AGAIN` ends the run `UNREACHABLE`), because a create
answers `202` before its build runs and has no exit status to carry one (ADR-0176). A fixture project's build is one
`COPY` over the base `case_server_images` just built, so the layer cache answers it; `case_base_image_lazy` is the
other shape, because the base it removes is the one whose `RUN`s fetch from `apt` and from npm, and those are rebuilt
whenever the cache cannot answer them. They are the only cases that
measure a `docker build` this program started *on a session's behalf* rather than as a deploy step.

## What a case needs, and what a SKIP means

A `SKIP` with its reason is a fact about *this machine*, never a defect in the tree: the case measured nothing, and its
`ok` line is withheld, so the run's last line counts them; the table below says what each one needs. How many cases the
phase holds is said once, in the heading above the group table, and is not restated here.

| Needs | Which cases |
| --- | --- |
| nothing beyond the artifact | the boot, guard, event-log, session-lifecycle, git and deploy cases — this is the cheap majority |
| a Docker daemon | the container, isolation, image and build cases, the session's terminal with a pane on it, five of the eight deploy cases in their container, and `case_docker_preflight` |
| `$HOLOSMITH_TEST_IMAGE` (default `pi-agent:local`) | the mount and reconcile cases, the two terminal cases (which build a stand-in `pi` over it), and the five deploy cases that boot a machine in a container |
| python3 | the cases that read a database or speak a socket by hand, `case_terminal_pane` (the pane's WebSocket), and `case_web_update` (it needs `free_port`) |
| a network for one pinned base | the two product images and the project image: a host that cannot fetch is red here, not quiet |
| a path short enough for `AF_UNIX` | `case_web_update`, whose drain socket is under the checkout, and `case_deploy_ssh` and `case_deploy_with_gate`, whose own sockets are under `$WORK`: each prints `SKIP … the socket path is <n> bytes and AF_UNIX caps one at 107` rather than failing. The five deploy cases that boot a machine bind inside a container, where the tree is mounted a second time at a short path (`deploy_short_tree`), and `case_deploy_switch_back` binds no socket at all |

## Four traps, in the order they bite

1. **`--no-build` measures whatever is already in `dist/`.** The `serve` cases are facts about that file — the deploy
   cases install it, switch to it, and read its `version --json` — so an artifact built before the newest migration
   reports one schema while the database records another, and cases fail about the artifact rather than about the tree.
   The full gate's phase order is `test` then `build`, which is what keeps a green run honest; a `--no-build` run after
   a migration is repaired by `scripts/build.sh` by hand, not by a code change.
2. **The build phase is red on a dirty tree** — by design: the artifact's `git_tag` must be this tree's, and a
   `-dirty` describe is not.
3. **The deploy cases want a container, not a daemon-facing boot.** A run's unit has to be the one the account's user
   manager loads, which needs a `/etc/passwd` whose home is inside a scratch tree, so five of the eight run the artifact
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
