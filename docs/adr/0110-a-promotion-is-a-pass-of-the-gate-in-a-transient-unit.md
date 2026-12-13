# A promotion is a pass of the gate in a transient unit, and the tailnet is the authority that presses it

**Superseded by ADR-0134:** the verb and D2's requirement, and D5's image argument. D1 (the tailnet is the authority),
D3 (the candidate is a clean `master`) and D4 (the transient user unit, its `--collect` lock and its `UMask`) stand
unchanged, and so does the correctness-not-safety section: what the route starts is now the candidate tree's own
`scripts/deploy.sh --with-gate`, so the gate is a phase of the run rather than the requirement in front of it. This
file is the record of what was decided here, and D1, D3 and D4 are still the shipped design.

The web app can create a session, prompt it, merge its branch and publish it, and it can do nothing else that touches
the machine: no route rebuilds, promotes or restarts anything, and `POST /api/sessions/{id}/merge` is the furthest any
request goes with the host's own git — it moves a target ref and stops there. That is a decision, not an omission, and
it is recorded twice: `crates/holosmith/src/drain.rs`'s "Why a socket and not an endpoint", and ADR-0060 D2. Both say
the same thing in the same shape — the machine's restart authority is reachable through a file and not a route, so a
phone that can reach the control origin still cannot use it.

This ADR takes the opposite decision for promotion, and it is not an argument that the drain was wrong. The drain is
one bit on `AppState` and one policy that stops idle sessions; a promotion writes a release directory, switches
`current`, builds the two product images, restarts the unit through `systemctl` and puts the previous release back if
the new one does not answer. Putting the drain on the wire would be a smaller act than what ADR-0060 refused; putting
a promotion there is a larger one — so it is a decision before it is code, and this is the decision.

Five decisions, each with the alternative it refused: **anyone the tailnet admits may press** (D1); **a passing
verification is the only requirement, in place of `--acknowledge-review`** (D2); **the candidate is a clean `master`
of the source tree, and nothing else** (D3); **the job is a transient user unit, not a child of `serve`** (D4); and
**the gate runs in the running release's agent image** (D5). One consequence is not mechanical and has its own
section: verification is a **correctness** gate, not a safety gate, because it runs the candidate's own code with the
operator's authority.

**What has landed since, and what has not.** The candidate resolver (`candidate::resolve`, `[update] source`), the
launcher (`update::start`, the transient user unit), the verb (`holosmith update`, which is one pass of the gate and
then `promote`'s pipeline, with the free-space check in front of it and one JSON report behind it), the digest line
in `scripts/build.sh`, and the three routes — `POST /api/update`, `GET /api/update`, which answers the report file and
the log after the restart the job performs, and `GET /api/update/candidate`, which says what a press would make live
before there is a press — are in the tree, and so are the **page and the button**: the app's **Service** screen at
`/service` — whose shape since ADR-0158 is one button, one status line and one run's log — which shipped drawing the
live version, whether the machine is draining, `master`'s commit and tag, one button with the wait it starts stated
before the press, and the job's own lines while it runs and its ending when it stops.

The screen is a screen of its own and not a card on the **Computers** screen, which owns "what is this machine
running" for every machine and this one included: a promotion's job prints for three quarters of an hour and its lines
do not fit in a card, so this machine's card gained **one sentence and a link** to the screen and nothing else. That is
the placement this ADR owes the app a sentence about, and it is the whole of what it costs the card. The candidate is a
route of its own rather than a field on `GET /api/update` because that one is polled while a job runs and the candidate
is five `git` children: a field there would make every poll five processes, and the report's own `candidate` is the
commit a run was *about*, not the commit a press would make live now.

What is still **not** in the tree is a measurement of the whole path: no promotion has been started from a browser, and
the sections below that answer questions those changes own still say so rather than pretending otherwise.

## Superseded in part: ADR-0060 D2, and ADR-0082 D2's review gate

**ADR-0060 D2** is about the drain socket, and almost all of it stands: the path, `--admin-dir`, and the three
bind-time rules are unchanged, and so are D1 and D3–D9. The half this ADR supersedes is D2's closing paragraph, which
is a general claim and not a fact about the socket:

> The socket is **0600** and the directory **0700**. There is no authentication of its own: on a deployed host only the
> service user can open the file, so being able to open it *is* the authorisation, and the API table's "not reachable
> over HTTP" is then a fact about the filesystem rather than a claim about a route.

The fact is still true of `<admin dir>/drain.sock`, and the drain stays on it. What this ADR supersedes is its use as the
answer to "who may restart this machine": a promotion is a decided route, so the authority ADR-0060 described sits on a
route as well as on this socket, and the drain stops being the machine's only machine-touching act. `drain.rs`'s header
sentence — "no route, no guard, no CORS layer, no `App` — so a phone that can reach the control origin still cannot
drain the machine" — likewise stays true of the drain and stops being true of the machine.

**ADR-0082 D2** is superseded in part for the second time. ADR-0086 removed its first half (the privileged-install
check); this ADR removes the second, which is the review gate:

> **The review gate is `--acknowledge-review`, and the pipeline cannot run without it.** … a review is a human act;
> the flag is the *record* of it, printed with the digest and the tag it acknowledges so the log says which binary was
> reviewed.

A passing verification replaces that word for a promotion the browser starts, and D2 below is the argument. ADR-0082's
D1 and D3–D13 stand, including the pipeline's order, its refusals and the switch-back that follows a failed health
poll; what changes is only *what is required before the pipeline may run*.

Both files carry the marker in the shape ADR-0088 left on ADR-0086: a `Superseded in part by ADR-<n>:` line at the top of
the superseded section, naming what moved and, after the dash, what stands. A reader who arrives at the old decision first
learns which half moved, and a reader who arrives here learns which half stands.

## Five facts, each quoted from the tree

Every decision below rests on one of these, so they are quoted rather than paraphrased. Each is a line in this tree
today; a later change that contradicts one of them makes this ADR wrong, not merely old.

**The owner check is vacuous for a caller that sends no login.** `crates/holosmith/src/http/guard.rs`, inside
`Guards::check`:

```rust
                // Direct access, not behind `tailscale serve`: there is no login to check.
```

The arm below it is `(None, _) => true`: a request with no `tailscale-user-login` header is not answered `bad_owner`
whenever `owner` is configured, and with `owner` unset the check does not run at all.

**A forwarded call is authored by the hub, so a peer cannot tell it from a call at its own origin.**
`crates/holosmith/src/trust.rs`:

> The hole it closes is the one ADR-0074 recorded rather than discovered: [`crate::forward::request_head`] authors a call
> whose `Host` and `Origin` are the peer's own and which drops `tailscale-user-login`, so a peer cannot tell a
> forwarded call from a call at its own origin — and its `owner` check is vacuous for one.

And the headers are `crates/holosmith/src/forward.rs`'s: `Host` and `Origin` are the peer's own origin, and
`X-Holosmith-Client: 1` "is this machine saying it is one". The route that relays them, in
`crates/holosmith/src/http/forward.rs`, is one wildcard path for five methods — "One wildcard route rather than a
second registration of every session route, and the peer's paths stay its own."

**The unit is a user unit, and its cgroup outlives `serve` by thirty seconds at most.** `deploy::unit_text` renders
this `[Service]` section (`{exe}` and `{config}` are its format string's placeholders):

```text
[Service]
Type=simple
UMask=0077
NoNewPrivileges=yes
LockPersonality=yes
RestrictSUIDSGID=yes
RestrictNamespaces=yes
RestrictRealtime=yes
SystemCallFilter=@system-service
ExecStartPre={exe} doctor --quick
ExecStart={exe} serve --config {config}
Restart=on-failure
RestartSec=5s
KillMode=mixed
TimeoutStopSec=30s
```

`[Install]` is `WantedBy=default.target`, so it is the operator's **user** unit (ADR-0088), not a system one.

**`scripts/build.sh` prints the digest and writes no digest file.** Its last loop prints
`<sha256>  dist/<triple>/holosmith (N bytes)` and leaves one file behind. `holosmith build` writes two: `builder::DIGEST`
is `"holosmith.sha256"`, and `write_digest` writes `format!("{built}  {BINARY}\n")` — the shape `sha256sum -c` reads.

**The gate's own container cases own the absent state of the two product tags.** `scripts/verify.sh`'s
`case_server_images` removes `holosmith-proxy:<version>` and `agent-image:<version>` at its start, asserts each is
gone, and rebuilds them by running the **candidate artifact's** `server deploy`:

> This case owns the absent state: the deploy's own proxy containers go first (a running container pins the image it
> was started from, so an untag with them up fails and the build that follows would be a no-op), then both tags are
> removed — and the removal is *asserted*, because "the image was already there" is exactly the state this case exists
> to rule out.

## D1 — Anyone the tailnet admits may press

A promotion route carries **no rule the merge route does not already have**: ADR-0010's four header checks, then
`trust::Trust::admit` where it applies, and nothing else. No login-header requirement of its own, no owner check beyond
the guard's, no separate promoter credential. The authority is `tailscale serve` and the tailnet's ACLs — exactly what
it is for merge, publish, delete and every other mutating route today.

**Rejected: a `tailscale-user-login` requirement on this one route.** The header is absent on a direct call and the
guard's own words for that arm are "Direct access, not behind `tailscale serve`: there is no login to check", so a
requirement here would be a second owner check beside the configured one, disagreeing with it in the one case the first
exists for. It would also have to answer what the login *is*: the header names the tailnet user, one operator's tailnet
has one user, so the check would admit everybody it could see and refuse only the call that arrived without the header —
the shape of a rule that looks like a boundary and is not one.

**Rejected: an owner check beyond the guard's.** The config's `owner` exists, is optional, and is already applied
where a machine wants it — and `docs/config.md` says in the same row what it is worth: "this is a check on the proxy in
front, not an alternative to tailnet ACLs". A promotion-only spelling of it would be a second identity model for one
button, and it would still not be a boundary: a hub writes a forwarded call's headers, so the check would be about
which machine relayed the button and not about who pressed it.

**Rejected: a separate promoter credential** — a token, a key in `keys.toml`, a password prompt. Every other
machine-touching act on this API is authorised by the tailnet, the credential would need a store, a rotation and an
answer to where the browser keeps it, and it would no longer be "the authority is `tailscale serve`" — it would be "the
authority is `tailscale serve` plus a shared secret from a phone". A secret a phone keeps is not a boundary; it is a
second thing to leak, on the device that is most likely to be lost.

**Recorded consequence, not a discovered one.** A hub page can promote **any registered host**. The hub's forward route
is `/api/hosts/{name}/{*rest}` — one wildcard for five methods — and `forward::request_head` writes the peer's `Host`,
the peer's `Origin` and `X-Holosmith-Client: 1`, so the peer's four checks pass for a call the browser made at the hub.
The owner check is vacuous for that call, as `trust.rs` says in as many words, and `Trust::admit` admits a listed hub
by *machine* name (or, with `allowed_hubs` empty, admits anything: the config's "ACLs only" arm). The consequence is
therefore not "a hub can promote its own machine"; it is that a page served by one machine can promote every machine
the registry holds, and the tailnet's ACLs are the whole of what stands in the way. That is the same consequence merge
already has, and it is written here because a reader will reach for the owner check and find it empty.

## D2 — A passing verification is the only requirement

`--acknowledge-review` is replaced by **the gate**: `scripts/verify.sh` — the proof, not `scripts/gate-quick.sh` — run
in a container on the machine's daemon, **full and not `--no-build`**. The reason for that last part is the whole of
the decision: the artifact the gate's `build` phase produces is the artifact that gets promoted, so a gate that skipped
the build phase would either promote nothing or promote bytes no phase measured. `scripts/verify.sh`'s own usage line
is where the flag comes from — `Usage: scripts/verify.sh [--keep] [--no-build]`, the line as it stood when this was
written; that usage line has since grown a selection, `--case`, `--phase` and `--list` (ADR-0173), and `--no-build` is
still the flag this decision is about — and its `build` phase is
`run_phase build scripts/build.sh` followed by `run_phase embed scripts/check-embed.sh`, with `scripts/check-static.sh`
as `scripts/build.sh`'s last step.

**Rejected: `--acknowledge-review` kept beside the gate.** Then the pipeline has two required words and the weaker one
is the product's record: a human's acknowledgement says the diff was read, and it says nothing about whether the tree
builds, whether its tests pass or whether the smoke run's candidate can serve a session. A promotion that carries a
review flag and a green gate is a promotion whose flag adds nothing but a step; one that carries the flag and no gate
is the pipeline this ADR exists to change.

**Rejected: `scripts/gate-quick.sh`.** It is the worker's gate — `cargo fmt`, `clippy`, `cargo test --lib` and only the
integration binaries a change names — and its own last line says the tree is not proven. A promotion is the tree being
proven.

**Rejected: `scripts/verify.sh --no-build`.** It skips the two artifact phases and assumes `dist/` already holds the
artifact (`SKIP build and embed: --no-build (the artifact must be in dist/ already)`). There is no artifact before a
promotion builds one, and "assume the artifact" is precisely the review-artefact mistake ADR-0082 D2 already refused.

**Rejected: a separate review artefact check** — a file naming a review, a signed tag, a marker in the release tree.
ADR-0082 D2 refused it in these words: "nothing in this build can tell a review from a file that names one, so it would
be an assertion that measured a filename". A green gate is the opposite kind of thing: it is a measurement.

**The cost, accepted.** The gate is the proof and it is also the whole wait: `AGENTS.md` measures it at "about half an
hour on this host once `target/` is warm", "nearer forty in a fresh worktree", and "34 to 43 minutes when the image
cases rebuild `agent-image`" — which is the run a promotion always gets, because `case_server_images` removes both
product tags before it does anything. So a promotion is that run plus the pipeline's own steps: **about three quarters
of an hour**, and while it runs the **log is the only detail**. `GET /api/update` answers the report's `state` —
`running`, its `since`, and the steps that have finished — and the log's last lines, so a caller can say that a run is
under way and show what the gate is printing; it cannot say how far along the run is, because the report gains a step
only when that step ends and the gate is one step. Accepted for now, and the first thing to improve later — nothing in
this decision depends on the route learning to report progress.

## D3 — The candidate is a clean `master`, and nothing else

The candidate is one commit: `git -C <source> rev-parse master`, refused unless `git status --porcelain -uall` is
empty. Nothing unmerged, nothing unstaged, no untracked file. Two reasons, and the first is the release tree's own
rule: `scripts/build.sh` bakes `git describe --tags --always --dirty` into the binary, so a dirty tree builds a release
directory whose name says `-dirty` — a name a rollback can never reproduce from a commit, because there is no commit
whose bytes are those. The second is ADR-0082's: a release directory is named after the candidate's own `git_tag`, and
a name is only a name if a commit answers to it.

`-uall` is spelled because `git status --porcelain` respects `status.showUntrackedFiles=no`, and a repository config
that hides untracked files would hide exactly the case this check exists for.

**Rejected: promoting an arbitrary ref** (`--ref`, a tag, a branch). The commit a release directory names would stop
being derivable from the tree it was built out of, and there would be no answer at all to "which commit did this
machine make live" — the question D3 answers for free.

**Rejected: promoting a worktree** — a session's `.worktrees/<id>` on `agent/<id>`. A merge is what turns one of
those branches into the target, and a promotion that read a worktree would make the live code a session's branch with
no merge and no review in between.

**Rejected: a dirty tree, with the `-dirty` tag accepted.** It is the same refusal as the first alternative seen from
the other end: the tag would say a commit and the bytes would not be that commit.

**What the check is not.** `target/`, `dist/` and `web/node_modules` are gitignored, so the gate's own writes — about
10 GB of them, see below — leave `git status --porcelain` empty. That is why the check is a **precondition of
starting** and not a promise kept over the run: it names the tree the build began from, and a file the build writes is
invisible to it either way.

**And what "clean master" does not answer.** `POST /api/sessions/{id}/merge` already moves a target ref, but nothing
resolves "which commit would a promotion make live": `[merge] targets` defaults to `["main", "master"]` per project, so
a project whose sessions merge into `main` leaves `master` where it was, and a promotion would build `master` anyway.
The route's answer is `git rev-parse master` and a release tag that comes back through `git describe`; a later change
owns the rest of that question.

## D4 — The job is a transient user unit, and not a child of `serve`

The promotion runs as a **transient user unit**: `systemd-run --user --unit=holosmith-update --collect`, output to a
file, one at a time by unit name. This is the industry shape — the job is the supervisor's sibling, not its child —
and here it is forced rather than preferred.

**The cgroup fact.** A child of `serve` lives in `holosmith.service`'s cgroup, and the unit's `[Service]` section says
what happens to that cgroup on the restart a promotion ends with (quoted above): `Type=simple`, `Restart=on-failure`,
`RestartSec=5s`, **`KillMode=mixed`** and **`TimeoutStopSec=30s`**. `KillMode=mixed` sends `SIGTERM` to the main
process only and `SIGKILL` to every other process of the unit's cgroup, and `TimeoutStopSec` is the bound on the whole
stop. So the child that was going to watch the new release and put the previous one back is killed by a signal it
cannot handle — at the latest thirty seconds into the stop, and in practice as soon as `serve` has exited — while the
health poll it would have had to outlive runs for twenty seconds. The process that performs the restart cannot be the
process that supervises it.

**Rejected: a detached container.** It survives the restart by construction, and it cannot finish the job: step 6
restarts the unit with `systemctl --user restart`, which needs the operator's **user bus** and a `systemctl` the agent
image does not ship. `crates/holosmith/images/agent.Dockerfile` says what the gate does instead — "what the gate
supplies itself — `tailscale`, `systemctl`, `journalctl` and `loginctl` stand-ins, the mounted `docker` CLI — stays out
of this recipe" — and a stand-in is what a *test* has, not what a product can ship. A container that can restart the
operator's service is a container with the user bus mounted into it, which is a bigger authority than the promotion
needs and one no other part of this system has.

**Rejected: a child of `serve`** — for the cgroup fact above, and for one more reason: a promotion that restarts the
service is a promotion whose supervisor has to be alive after the service stops. `serve` is the thing being replaced.

**Rejected: a system unit** (`systemd-run` without `--user`). It needs root, and since ADR-0088 an install is the
operator's own account and a deploy escalates nothing; a promotion that asked for root to start its own job would be the
one privileged step in a pipeline whose every other write is plain `std::fs` as the release tree's owner.

**One at a time, by unit name.** `--unit=holosmith-update` is also the lock: systemd refuses to start a second unit
under a live name, so two presses are one promotion and the second answers a refusal naming the one already running.
`--collect` is what makes the name usable again once the unit has exited — including a failed one — so the name is
transient and not a reservation.

**The launcher's environment is the unit's, and it needs no `--setenv`.** `systemd-run --user` has to reach the
operator's user manager from inside `holosmith.service`, and a unit carrying neither `XDG_RUNTIME_DIR` nor
`DBUS_SESSION_BUS_ADDRESS` cannot: it answers exit 1 with a sentence about the bus it could not reach, and no unit is
started. Either variable reaches the manager on its own, and both machine shapes measured below present one — the
desktop unit carried both, because the operator's graphical session had imported them, and a **linger-only**, headless
machine's manager carries `XDG_RUNTIME_DIR` from the moment it is active (**Fact 4**). That is why `deploy::unit_text`
gains no `Environment=` line and the launcher needs no `--setenv`.

**What the later change owns.** The route's own answer (an accepted start, the unit's name, the log's path), the
file the output goes to, and the exact `systemd-run` argv. This ADR decides the mechanism and the naming rule, because
they are what the cgroup fact forces.

## D5 — The gate runs in the running release's agent image

Candidate first, image second, and the order is the point: the *candidate's* image cannot exist before the candidate is
built, so the gate that builds it must run in an image that already does. The image is therefore the **running
release's** — `HOLOSMITH_VERIFY_IMAGE=agent-image:<this binary's version>` — and `server deploy` is what guarantees
that tag exists, since its step 3 builds both product images when their labels say they do not match.

The wrapper is `scripts/verify-in-container.sh` (ADR-0109), and this is a fact about it rather than a preference:
it already defaults to `agent-image:<the version in Cargo.toml>` and already refuses with the sentence that names the
repair when the tag is missing — "the image $image is not on this daemon: run 'holosmith server deploy' to build it, or
set HOLOSMITH_VERIFY_IMAGE to the one the gate should run in". A promotion passes the tag **explicitly** rather than
letting the default stand, because that default is read from the tree's own `Cargo.toml` — which, in the source tree a
promotion builds, names the *candidate's* version, and the candidate's image is the one thing that cannot exist yet.

Inside that container the gate does the building that matters: the `build` phase runs `scripts/build.sh`, which builds
the web app, sets `HOLOSMITH_REQUIRE_WEB=1`, builds **both** musl artifacts and ends with `scripts/check-static.sh`;
and `case_server_images` builds the candidate's own `agent-image` and `holosmith-proxy` from the **candidate's own
embedded recipes**, because the recipes are embedded in the binary and the labels come from its `version --json`. That
is the only way the candidate's image can be built correctly: the deploy that builds those tags has to be the
candidate's own binary — run by any other, the tags and the labels are that binary's release, and the candidate's image
still does not exist.

**Rejected: `holosmith-builder` and `holosmith build` on this path.** They are the operator's release path (ADR-0080,
unchanged) and they stay it: a `holosmith build` container has the source for the tree it runs `scripts/build.sh` in,
and it cannot run the *gate*, which needs the daemon, the git dirs and the sockets ADR-0109's wrapper mounts. More
directly, the candidate's image cannot exist before the candidate, so the builder path cannot produce the image the
gate is asked to run in.

## The chain, in as many words

**Verification is a correctness gate, not a safety gate.** `scripts/verify.sh` runs the **candidate's own** code:
`scripts/build.sh` from the candidate tree, the cases' own copies of the candidate's `serve`, `deploy` and `upgrade`,
and `docker build` through the machine's daemon. It runs all of it as the operator, and it needs the Docker socket —
which is host root by another name, since anything that can reach the socket can mount `/`. So "the gate passed"
proves the candidate **works**; it does not prove the candidate is **safe**, and it executes whatever the candidate
contains with the operator's authority. A tree whose `scripts/verify.sh` printed `verify: <n> assertions, ok` and then
did something else is a tree the gate would pass.

With D1 that is a chain, and it is one sentence: **anyone the tailnet admits can merge to `master`, and whoever presses
promote then runs that tree as the operator.** The decision is that this is acceptable on a **single-operator tailnet**
— one person, one set of machines, one set of credentials, and no boundary between them to defend — and that it is the
**first thing to revisit if the tailnet ever holds more than one person**. At that point the two halves of the chain
stop being one person's and the answer is not a new flag on this route: it is that both halves need the boundary, and
that is a different ADR.

## Two image facts the later change must not discover the hard way

**The gate owns the product tags, and it can leave them gone.** `case_server_images` removes
`holosmith-proxy:<version>` and `agent-image:<version>` at its start, asserts both are gone, and rebuilds them by
running the candidate artifact's own `server deploy` — so the tags a green gate leaves are labelled from the
**candidate**, which is exactly what the promotion that follows wants. A gate that dies between the two steps leaves the
machine with **neither** tag: no `agent-image:<version>` for a session to start from and no `holosmith-proxy:<version>`
for it to reach, which is a machine that cannot run a session at all. The repair is one command, `holosmith server
deploy`, and the promotion's failure sentence has to name it — the gate's own `FAIL` line names the case, not this
consequence. When the candidate and the running release share a version string, the tag being removed is the one the
gate's own container was started from; a running container holds its layers, so the run continues, and that is why this
is a fact about tags rather than about the gate.

**A candidate that changes `Cargo.lock` cannot be verified in-container at all.** The agent image carries a vendored
crate set, and it carries the **running** release's: `scripts/check-crate-set.sh` compares this tree's `Cargo.lock` with
the image's own marker and exits **3** when they differ, with

> check-crate-set: … names a different `Cargo.lock` (…) than this tree's (…), so a crate this tree needs is missing from
> the image and cargo reports it as not found in the registry index: rebuild agent-image on this host, because this is a
> stale image and not a code fix.

For a promotion that sentence is the wrong diagnosis and the right boundary. The image is not stale — it is the running
release's, and the candidate is newer — and the fix is the one `AGENTS.md` already names in three parts: a new crate is
a **host act** (manifest and lock on a host with `cargo fetch --locked`, then a rebuilt `agent-image`), because a
session's container has no registry and a promotion's gate has no way to add one. So the route must refuse a candidate
whose lock differs **before** it starts anything, in words that name the host act: the candidate's `Cargo.lock` changes
the crate set, the running release's image vendors another, and a host has to build and deploy the image from the
candidate tree before this machine can verify it. A gate that exits 3 instead would read as a broken registry — the
exact misreading `scripts/check-crate-set.sh`'s own header exists to prevent.

**Of that, one half has landed and one has not.** The gate now answers 3: `scripts/verify.sh` runs
`scripts/check-crate-set.sh` as a precondition before its first phase and exits the check's own status, so a candidate
whose lock the running release's image does not vendor reaches `holosmith update` as **3** in the run's opening
seconds rather than as a red `FAIL` — `case_agent_toolchain`'s `vendor/lock` assertion minutes in, or `could not be
found in registry index` out of the offline build well after it — and `crates/holosmith/src/pass.rs`'s
`Verdict::StaleCrateSet` turns that code into the host-act sentence above, so the misreading does not survive into the
report a caller reads. What is still owed is the *before*: nothing refuses such a candidate before the gate is spawned,
so the repair is read once the gate has started rather than instead of it.

**Amended by ADR-0187:** the before landed as the press's last refusal. `POST /api/update` runs the candidate tree's own
`scripts/deploy.sh --check` — the gate's first precondition, asked where no gate has been spawned — and answers
`409 stale_crate_set` with that script's sentence when it answers **3**; a check that could not be made refuses nothing
(ADR-0044). The gate's own exit-3 path above is unchanged, and ADR-0127 D3 still holds: the binary reads no lock and
knows no marker, and what it runs is the project's own script. The names this paragraph is dated by have moved since:
`pass.rs` is `scripts/deploy.sh`'s `gate_verdict`, with `machine_state_verb` the command it names (ADR-0134), and the
image is this project's own, `hs-holosmith:<digest>` (ADR-0126).

## What a promotion costs, and what the operator has to act on

- **The run.** About three quarters of an hour, one log file, nothing else (D2). The unit is the only handle: its name,
  its state and the file its output went to.
- **The disk.** The gate writes about 10 GB into `<source>/target/` and `dist/`. ADR-0107 measures `target/` at 9.2 GB
  after `cargo build --locked`, `cargo clippy --all-targets` and `cargo test --no-run`, and at 9.6 GB after both musl
  release builds — which is where the round figure comes from, and `dist/` and `web/node_modules` are on top of it.
  The route therefore checks free space on the filesystem that holds `<source>` **before** it spawns the unit and
  refuses with a number — the space it found and the space the run needs — because a run that fills the disk takes the
  machine's database down with it. Whether that number is a config key beside `session_disk_soft_gb` or a constant is
  the later change's; the requirement is that the refusal carries the figure.
- **One missing line in `scripts/build.sh`, and it is required rather than nice.** The gate's build phase leaves
  `dist/<triple>/holosmith`, and `promote::read_candidate` reads `<binary>.sha256` beside it and refuses the candidate
  without one: "`holosmith build` writes the artifact and its digest beside each other, and a promotion reads both — a
  file with no digest is not a build this machine can promote". `scripts/build.sh` computes that digest for its printed
  line and writes no file. The later change adds the write, in `builder`'s own shape (`<digest>  holosmith` in
  `holosmith.sha256`), so that the two writers of a release directory agree about what a build is. Everything else
  `read_candidate` asks — `builder::artifact_problem`, `version --json` as one child — already answers about that
  artifact.

## What this ADR does not decide

- **The route's name, its method and its answer shape.** One mutating route under `/api/`, guarded like merge, is the
  whole of what D1 requires; a `ReadOnly` kind beside it, a status reader, and a cancel are surfaces nobody has asked
  for and each would be a decision.
- **`--acknowledge-review`'s life on the operator's own verb.** D2 replaces it as the requirement for a promotion the
  browser starts. Whether `holosmith upgrade` keeps the flag as the hand path's word, or loses it to the same gate, is
  the later change's — it is a change to a landed command's contract, and this ADR only supersedes the claim that the
  *pipeline* cannot run without a human's acknowledgement.
- **Whether the gate's `--keep` and the run's work dir are the route's to clean.** `scripts/verify.sh` already has the
  cleanup machinery and a killed run's evidence is its `work dir kept:` line (ADR-0089); a promotion that spawns it
  inherits the question and adds nothing to it.
- **Where the update log lives and how long it is kept.** A file under the data root is the shape; a rotation is the
  backups' question (ADR-0082 D9) and not this one's.

## Measured on real machines: the launcher, the log and the restart

The four facts below are the whole mechanism and not a detail of it, and no case in this tree can give them a real
systemd: the gate runs in a container, which has no manager at all, and no case could own the operator's own user
manager even on a machine that runs one — so every case puts a script that records its argv where `systemctl` and
`systemd-run` would be. They were measured **by hand**, on machines whose systemd is real — Facts 1 to 3 on Ubuntu
24.04 on `adamolsson-WRT-WX9`, **systemd 255 (255.4-1ubuntu8.18)**, with one live user unit `holosmith.service`
(MainPID 2686, a release that predates the update route — `/api/update` answers `404 no such endpoint` there) and
nothing about that service touched: no deploy, no restart, no release moved — and Fact 4 on a headless machine of its
own, named where it appears, with nothing of an operator's there to touch.

The desktop's probe was a **transient** unit of its own, `holosmith-probe.service`, carrying the deployed `[Service]`
section's stop properties and its sandbox — `Type=simple`, `UMask=0077`, `NoNewPrivileges=yes`, `LockPersonality=yes`,
`RestrictSUIDSGID=yes`, `RestrictNamespaces=yes`, `RestrictRealtime=yes`, `SystemCallFilter=@system-service`,
`KillMode=mixed` and `TimeoutStopSec=30s` — with the four lines that aim the section at a release absent and replaced
by the probe's own (`ExecStart=`, `ExecStartPre=`, `Restart=`, `RestartSec=`), started with the environment read out of
`/proc/2686/environ`; its `ExecStart` ran the launcher's own argv (`update::argv`'s, word for word as it stood then):

```text
systemd-run --user --unit=holosmith-update --collect \
  --property=StandardOutput=append:<data>/update.log \
  --property=StandardError=append:<data>/update.log \
  --property=WorkingDirectory=<source tree> \
  -- <program> <argument>...
```

The argv has one more word now: `--property=UMask=0077`, after `WorkingDirectory=` and immediately before `--`. That
probe carried no `UMask=` and did not have to — Fact 2's second unit measured the property on its own, and what it
buys is the mode the log is created under.

The job behind it did what a promotion does in miniature: it wrote both streams, asked the manager about itself, ran
`systemctl --user restart holosmith-probe.service` — the restart a promotion performs, aimed at the unit that started
it — then slept ten seconds and recorded that it was still alive.

**Fact 1 — `systemd-run --user` from inside the unit reaches the operator's user manager.** From inside a unit of the
deployed service's own shape, in a cgroup of `…/app.slice/holosmith-probe.service` and with the environment read out of
`/proc/2686/environ` — `XDG_RUNTIME_DIR=/run/user/1000`, `DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus` —
the launcher answered:

```text
Running as unit: holosmith-update.service; invocation ID: 90f12ada299b4db091f188698a8177d9
systemd-run exit=0
is-active exit=0 said=active
```

The job landed in a cgroup of its own — `…/app.slice/holosmith-update.service`, not the service's — and the
`systemctl --user restart` it ran, from inside the transient unit and aimed at the unit that started it, answered
`restart exit=0` at `2026-11-25T14:32:24+01:00`: `promote`'s step 6 reaching the manager from the one place D4 puts it.
Which of the two variables a unit needs was measured in three further transient units, one per remaining cell of the
matrix:

```text
=== arm 1: XDG_RUNTIME_DIR set, DBUS_SESSION_BUS_ADDRESS unset ===
Running as unit: holosmith-update.service; invocation ID: 3a163eb10abd4ce48b7bccae82680ba3
arm1 exit=0
=== arm 2: neither variable ===
Failed to connect to bus: No medium found
arm2 exit=1
=== arm 3: XDG_RUNTIME_DIR empty, DBUS_SESSION_BUS_ADDRESS set ===
arm3 env: XDG_RUNTIME_DIR=[unset] DBUS_SESSION_BUS_ADDRESS=[unix:path=/run/user/1000/bus]
Running as unit: holosmith-update.service; invocation ID: eed0b9ca9fc446c09ca182d8dc83be0d
arm3 exit=0
```

So either variable reaches the manager on its own: arm 1 with `XDG_RUNTIME_DIR` set and no session bus, arm 3 with the
session bus set and no runtime directory, and one cell is the failure — arm 2, with neither, which answered
`Failed to connect to bus: No medium found` and exit **1**, this systemd's wording of it and the sentence the
launcher's `Err` wraps. What the matrix says is what a unit **needs**, not what a machine **has**: the probe's outer
environment also carried `DISPLAY=:1`, so both variables on this host were imported from the operator's graphical
session, and a **linger-only**, headless machine — `loginctl enable-linger` and no login session, which is the shape the
product is deployed as — is the one no cell here is. Fact 4 is that machine, and what it has is `XDG_RUNTIME_DIR`.

**Fact 2 — the `append:` file holds both streams, is appended to, and is readable after the restart.** Four runs wrote
one file and truncated nothing in it:

```text
$ stat -c '%A %U:%G %s %n' <data>/update.log
-rw-rw-r-- adamolsson:adamolsson 1371 <data>/update.log
$ head -2 <data>/update.log
job-stdout  start   pid=2381768 ... at 2026-11-25T14:32:20+01:00
job-stderr  start   pid=2381768 at 2026-11-25T14:32:20+01:00
$ tail -4 <data>/update.log
second-run stdout 2026-11-25T14:33:15+01:00
second-run stderr 2026-11-25T14:33:15+01:00
failing run 2026-11-25T14:33:18+01:00
after-failure run 2026-11-25T14:33:21+01:00
```

Mode `0664` is what a unit that sets no `UMask=` of its own gets, and a second transient unit measured that the
**unit's** `UMask=` is the knob rather than the manager's: started with `--property=UMask=0077` and a **fresh**
`append:` target, it produced a `0600` file, and a file the unit wrote itself was `0600` too:

```text
$ stat -c '%A %a %n' umask-log.log unit-made.txt
-rw------- 600 umask-log.log
-rw------- 600 unit-made.txt
```

So `0666 & ~0077 = 0600`: the unit's `UMask=`, and not the manager's, decides the mode of the file the manager opens
for `append:`. When this was measured the promotion's job unit was started with no `UMask=` property at all —
`update::argv` set the unit's name, `--collect`, the two output streams and `WorkingDirectory=` and nothing else — so
it inherited this user manager's default, `0002`, and `0666 & ~0002 = 0664` is where the `-rw-rw-r--` above came from.

**The launcher's argv now carries `--property=UMask=0077`**, which is the lever this measurement named. The job's log is
created `0600`, and so is a file the job creates without a mode of its own; that is the mode every other file the
machine writes under the data root already has — `server deploy` writes its files `0600`, and `deploy::unit_text`
renders the same `UMask=0077` for the service itself — so the service's files and its job's files are one rule rather
than two, and the one file a promotion writes most of is no longer the exception. The `0600` is the mode of a log this
argv **creates**: `append:` opens the file when it is there and does not change its mode, so a log an older release
created at `0664` keeps that mode until it is removed and the next run creates it afresh. The property is a
service property and not 240's: the floor in the section below is `append:`'s spelling, and the job's `UMask=` adds no
floor of its own.

The gate's `systemd-run` stand-in is a shell that opens the `append:` file with `>>` under the **gate's** umask, so what
a case can measure is the argv — the whole of it in `tests/update_api.rs`, and `case_web_update`'s tail match — and a
promotion's `0600` log stays the paragraph above and the unit that measured it: a by-hand fact on a machine whose
systemd is real.

`0600` is readable by the account whose unit this is (ADR-0088 D2: a user unit runs as its owner), which is the whole of
what the API's "read the job's answer" needs. That half is the citation and not a measurement — the run never read the
file *as* `serve`.

**And `append:` is not every systemd's spelling.** The host's own `systemd` `NEWS` says, under `CHANGES WITH 240`:

> `StandardOutput=`/`StandardError=` in service files gained support for new `append:…` parameters, for connecting
> STDOUT/STDERR of a service to a file, and appending to it.

So the floor is **240**, which is what `docs/requirements.md` states in its dependency table, scoped there to the
promotion: a 239 installs, boots and serves sessions like any other, and only a promotion's job asks for the two
`append:` properties. That half is quoted from `NEWS` rather than measured, because what a 239 answers for `append:` is
something only a 239 can show — and this machine is not one.

**Nothing in the tree reported a systemd version** when this ADR was written, so the floor was met at the first press
rather than before it.
`doctor` reports no program for `systemd` — what it reads is the unit **directory**, not a manager's, which `update.rs`'s
header states — so a 239 passes `doctor`, installs and serves sessions, and meets the floor when `systemd-run` refuses
the two `append:` properties. What that press got is `update::start`'s sentence for a start that did not take, naming
`systemd-run`'s own status and first stderr line and ending "this one did not start": it says what happened rather than
that the machine is older than the floor. That check arrived later and is ADR-0125's: `update::below_floor` asks
`systemctl --version` once, the route and both verbs refuse a machine under the floor with the version it reports, and
an unmeasurable version refuses nothing — so the version is named before a unit is spawned, and the sentence above is
no longer what a machine under the floor hears.

**Fact 3 — the job outlives the restart it performs, and the name is reusable afterwards.** The restart killed the
service instance that started the job and left the job alone: pid 2381763 was gone, pid 2381768 was alive and wrote
`job-stdout survived the restart pid=2381768 at 2026-11-25T14:32:34+01:00` — and the same on stderr — ten seconds
after the restart, then answered its own `is-active` with `self=active exit=0`, from a cgroup still at
`…/app.slice/holosmith-update.service`. That is the fact `KillMode=mixed` with `TimeoutStopSec=30s` cannot reach: the
job is not in the cgroup that stops.

A second press while the first was live was refused **by the manager**:

```text
Failed to start transient service unit: Unit holosmith-update.service was already loaded or has a fragment file.
press#1 systemd-run exit=1
press#1 is-active exit=0 said=active
```

which is exactly the pair `update::start` reads — a non-zero start, then `is-active` saying the unit is live, which is
`Answer::AlreadyRunning` and the route's `409 update_running`. It is the manager's refusal and not a stale lock: the
prose on stderr is not what the answer is built on, the second child's exit status is.

After the job ended, `--collect` reused the name — `Running as unit: holosmith-update.service; invocation ID:
d58cf87fca3d48e6aa29eeeda1010c18`, `systemd-run exit=0` — and the same after a job that **failed**: one whose program
ran `/bin/sh -c '…; exit 7'` started with `exit=0` and id `561ee8bb4e524d5d94b7482b18b2f14d`, and a third start with
the same name and id `8623844f42354bf199dd96218b3df876` after that failing one ended. Both of the manager's readings
said ended: `systemctl --user show -p ActiveState -p Result --value` answered `inactive` and `success` — what an
unloaded unit reports, which is why the launcher's question is `is-active` and never `show` — and
`systemctl --user is-active holosmith-update` answered `stdout=[inactive] exit=4 stderr=[]`, the `Some(3 | 4)` with
nothing on stderr that `update::start` reads as "the unit is not there, so nothing is running".

**Fact 4 — a linger-only, headless machine's units carry `XDG_RUNTIME_DIR`, and no session bus address.** This is the
shape the product is deployed as and the one Fact 1's matrix could not be: no login session, no graphical session,
nothing but `loginctl enable-linger` to start the manager, and nothing imported into it. Measured on
`ubuntu-4gb-hel1-1`, a KVM virtual machine running Ubuntu 26.04.1 LTS with **systemd 259 (259.9-0ubuntu0.1)** — no
`DISPLAY`, and no session of class `user` for that account — against a throwaway account `hslinger2` made with
`useradd --create-home` and never logged in: nothing was ever run as it through a login, linger was the whole of what
started its manager, and `runuser -u hslinger2 -- env -i …` is the only way that account was executed at all, which is
not a logind session. Its one session is the manager's own record — `Class=manager`, `Type=unspecified`. The sampling
says when the variable arrived: at the second the manager appeared it was `activating` with neither variable, and from
the second after that:

```text
t= 0s pid=2098007 active=activating XDG=N DBUS=N bus-socket=N
t= 1s pid=2098007 active=active     XDG=Y DBUS=N bus-socket=Y
```

and twenty untouched seconds later it was unchanged. Its block, read out of `/proc/2098007/environ` then and with
systemd's per-invocation variables removed, is:

```text
HOME=/home/hslinger2
LANG=en_US.UTF-8
LOGNAME=hslinger2
PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/snap/bin
SHELL=/bin/bash
USER=hslinger2
XDG_RUNTIME_DIR=/run/user/1002
XDG_SESSION_CLASS=manager
XDG_SESSION_ID=685
XDG_SESSION_TYPE=unspecified
```

`XDG_RUNTIME_DIR` is there and `DBUS_SESSION_BUS_ADDRESS` is not, and `bus-socket=Y` on its own would have answered
the wrong question: `/run/user/1002/bus` exists from the second the manager is active, and the address is still not
in the block. So a `serve` this manager starts has a runtime directory before the address is in its block. The block
handed to `env -i` verbatim, with nothing of the caller's leaking in, answers `exit=0`:

```text
$ runuser -u hslinger2 -- env -i <the block> systemctl --user show-environment
HOME=/home/hslinger2
…
XDG_RUNTIME_DIR=/run/user/1002
…
DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1002/bus
GPG_AGENT_INFO=/run/user/1002/gnupg/S.gpg-agent:0:1
SSH_AUTH_SOCK=/run/user/1002/openssh_agent
exit=0
```

and the address is there because the first connection to the manager starts the user bus, whose own startup is what
puts it in the block afterwards: the read above, the address not yet in the block and `XDG_RUNTIME_DIR` already
present, is the one that answers the question. The launcher's own argv, started by a transient unit carrying the
deployed `[Service]` section's stop properties and sandbox and given that block and nothing else — a unit this manager
starts inherits that block, since `deploy::unit_text` renders no `Environment=` line (Fact 1's `/proc/2686/environ`
read is the desktop's half of that) and the probe here was handed it explicitly — reached the manager from inside it,
and the job behind it wrote the `append:` log, asked the manager about itself, restarted the unit that had started it,
and was alive ten seconds after that:

```text
Running as unit: holosmith-probe.service; invocation ID: d511f9e1470c4d029e4bffc273b24bdd
outer exit=0
$ stat -c '%A %a %U:%G %s %n' <data>/update.log
-rw------- 600 hslinger2:hslinger2 687 <data>/update.log
$ cat <data>/update.log
press systemd-run exit=0 at 2026-11-27T13:17:59+00:00
job  start   pid=2098774 at 2026-11-27T13:17:59+00:00
job  stderr  pid=2098774 at 2026-11-27T13:17:59+00:00
job  cgroup=…/app.slice/holosmith-update.service
job  env xdg=[/run/user/1002] dbus=[unix:path=/run/user/1002/bus]
job  is-active self=active exit=0
job  restarting the unit that started it: 2026-11-27T13:17:59+00:00
job  restart exit=0 at 2026-11-27T13:17:59+00:00
press systemd-run exit=1 at 2026-11-27T13:17:59+00:00
job  survived the restart pid=2098774 cgroup=…/app.slice/holosmith-update.service at 2026-11-27T13:18:09+00:00
$ systemctl --user is-active holosmith-probe.service
active
```

which is the desktop's result repeated on the machine nobody had read: the log is `0600` from the launcher's
`--property=UMask=0077` (Fact 2); the job's cgroup is its own and not the probe's; `promote`'s step 6 reached the
manager from inside it, and the probe is `active` again afterwards; and the restarted probe's own second press was
refused with the first job still holding the name — `Answer::AlreadyRunning`, unchanged. The control is the cell
Fact 1's arm 2 named, on this machine: a unit with neither variable, which is exit **1** and, on 259, a sentence of
its own:

```text
$ runuser -u hslinger2 -- env -i HOME=/home/hslinger2 PATH=… \
    systemd-run --user --unit=holosmith-update --collect -- /bin/true
Failed to connect to user scope bus via local transport: $DBUS_SESSION_BUS_ADDRESS and $XDG_RUNTIME_DIR not defined (consider using --machine=<user>@.host --user to connect to bus of other user)
arm2 exit=1
```

where 255 worded the same failure `Failed to connect to bus: No medium found`, at the same exit status. Both lines are
`systemd-run`'s, and on a machine with neither variable the sentence an operator reads is a different child's:
`update::start` asks `systemctl --user is-active --quiet holosmith-update` after the refused start and builds its `Err`
from whichever stderr line **that** child wrote, naming `systemd-run`'s status only as a number — so what differs
between the two versions is the sentence an operator reads. The control above is a bare `systemd-run` on each machine
and not the launcher, so what the two versions are measured to differ in is their wording of this failure, not
`update::start`'s own output.

This machine is 259 and the desktop above is 255, so a linger-only machine on 255 is cited here and not measured. The
citation carries it because the variable is not something 259's manager invented: it arrives from `user@.service`'s
`PAMName=systemd-user` through pam_systemd, and that is the same file with the same line on both — `grep PAMName
/usr/lib/systemd/system/user@.service` answers `PAMName=systemd-user` on 26.04's 259 and on 24.04's 255 alike. What the
fact claims, that the runtime directory is there from the manager's own start and before the address is in its block,
is a fact about pam_systemd and not one about a version's manager.

**The mechanism stays as it is, and the environment is why.** Two changes this measurement might have forced, and
neither is taken: no `Environment=` line in `deploy::unit_text`, and no `--setenv` in the launcher's argv. The
deployed-shaped unit's own environment, read out of `/proc/2686/environ`, carries `XDG_RUNTIME_DIR=/run/user/1000` and
`DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus`; either variable alone reached the manager (arms 1 and 3,
`exit=0`); and only a unit with neither failed, at exit 1 (arm 2, and Fact 4's control on a second machine). The shape
that had never been read carries one of them too: a linger-only, headless machine's manager, with no login session and
no session bus address in its block, has `XDG_RUNTIME_DIR` before the address is there (Fact 4) — so the two
changes are refused on the machine the product is deployed as, and not only on the desktop the first measurement was
taken on. A `--setenv` would
hand the manager back a path the manager itself set, in service of a machine that already works, and
what a machine without either variable gets is what the launcher's `Err` carries: `update.rs`'s
`an_is_active_that_cannot_reach_the_manager_does_not_say_the_unit_is_missing` stands both children in with exactly that
answer and asserts the sentence says this machine cannot say whether a promotion is already in flight, rather than that
the unit did not start.

## What is not measured here

- **A real `systemd-run`, a real unit and a real restart, inside a promotion.** The mechanism itself is measured, by
  hand, on machines whose systemd is real: the four facts, the probes' shapes, the exit statuses and the log lines are
  the section above. What that measurement does not reach — a promotion pressed from a browser on such a machine, and a
  real pass of the gate inside the unit — is what the bullets **A promotion started from a browser, end to end** and
  **A pass of the gate end to end** are about, below. What *is* measured here is the argv: `tests/update_api.rs`
  points `deploy::Tools::systemd_run` at a recorder and asserts the whole command line D4 decided — `--user`,
  `--unit=holosmith-update`, `--collect`, both `append:` streams under the data root, `WorkingDirectory=` naming the
  candidate tree, `UMask=0077` after it, and the job's own words after `--` — and `case_web_update` stands in for the
  launcher with a script that does what the unit would: it reads those two properties and starts the job in a session of
  its own, which is how "a promotion outlives the restart it performs" becomes something a run can watch rather than
  something this ADR asserts. The `UMask=` is in that enumeration as an **argv word** and not as a mode: the stand-in's
  `>>` creates the log under the gate's umask, so this case asserts the argv only and the `0600` a promotion's log gets
  on a real machine is Fact 2's by-hand measurement.
- **A promotion started from a browser, end to end.** The page is the app's, and no browser is in the gate; what the
  routes answer is measured. `tests/update_api.rs` drives the two routes that file is about over a socket — `POST
  /api/update` and the `GET /api/update` it starts a job for — covering the refusals the module asks in order (`403
  update_disabled`, the four shapes of the `404` it drives, `422 stale_candidate`, `409 stale_crate_set` — the candidate
  tree's own script answering `3`, and the `202` that follows one answering `2` — `409 update_running`), the `202` that
  starts a job, both guards, and the report a `GET` answers before and after the process that started the job is gone —
  and `case_web_update` presses the artifact itself: `POST /api/update`, the job the route starts, the restart it
  performs, `GET /api/update` answering on the other side of it, and the release **directory** the process answering
  `/api/health` runs from — `releases/old/holosmith` after the rollback and `releases/<tag>/holosmith` after the
  promotion, read from `/proc/<pid>/exe`. The third route, `GET /api/update/candidate`, is measured a layer down:
  `tests/update.rs` builds the router over the same fixture checkout and reads its `403`, its `404` and its `200` over a
  socket, which is the only place the page's `Candidate` is checked against what the machine sends. What neither does
  is run the gate that press rests on, which is the bullet below, and what no case can is show two *different*
  versions on one machine: a gate has one artifact, so both releases a run holds are that one build, and
  `/api/health`'s `version` is a compile-time constant in it — one a release build's thin LTO splits into immediates,
  so not even a byte substitution can move it. A promotion across a version boundary is an operator's act —
  the next tree is built and its artifact promoted — and not something a gate case can manufacture without a second
  build, which is the second build path `AGENTS.md` refuses.
- **The Docker behaviour behind "a running container holds its layers."** `case_server_images` untagging the image the
  gate itself runs in has not happened in a promotion yet; it happens in every in-container gate whose candidate shares
  the running release's version, and a run that finishes is what would measure it.
- **The source tree's config key.** `[update] source` names the checkout, with a validator and a row in
  `docs/config.md`, and `candidate::resolve` is its one reader — reached from three places, which is the point of the
  candidate route: the job's own first step (`pass::pass`), `GET /api/update/candidate` rendering it for the page, and
  `POST /api/update` re-resolving it to compare a press's token against `master`'s now. That transition is measured
  now, over a socket: `tests/update_api.rs` presses `master`'s commit and gets `202`, and presses another one and gets
  `422 stale_candidate` naming both — with the four shapes of the `404` a press can reach beside it, each of them the
  one `no_candidate` code the envelope carries: a path that is not there and a directory that is no repository
  (`NotARepository` twice), a `master` with no commit (`NoMaster`), and a tree holding work its commit does not
  (`Dirty`). The two shapes that file does not drive are measured elsewhere: `NoCandidate`, an unset `[update] source`,
  by `tests/update.rs`'s candidate route, and `NotOnMaster` by `tests/candidate.rs` and the resolver's unit tests,
  neither of them over a socket.
- **A pass of the gate end to end.** `holosmith update` is measured by a fixture tree whose `scripts/verify-in-container.sh`
  records its argv and answers the exit code the test chooses, so the four steps, the exit-code translation and the
  report are facts about the command — and the run that is the point of D2, a green gate on a real machine promoting the
  artifact its own build phase wrote, has not happened yet. `case_web_update` is the same shape one layer up: its
  fixture gate exits `0` and the artifact it leaves is seeded by the case, so the promotion and its failure are real
  and the three quarters of an hour are not. The gate itself is measured separately (ADR-0109).

## Consequences

- The machine gains one mutating route whose work outlives the request, and the first mechanism on the request path
  whose supervisor is `systemd` and not a request's own task. Everything it can refuse, it refuses before the job
  starts: a dirty or non-resolving `master`, a candidate whose lock the image cannot build, and a disk with no room.
- `scripts/build.sh` gains its second file, and `promote::read_candidate` becomes the reader of the gate's output
  rather than of `holosmith build`'s — one artifact layout with two writers.
- The product tags become a promotion's business during the run: a green gate leaves them the candidate's, a dead one
  leaves them absent, and `server deploy` is the repair both times.
- `GLOSSARY.md`'s **Promotion** entry said a promotion is "the review gate acknowledged (`--acknowledge-review`)" first.
  That clause is now the pass of the gate, and an **Update** entry names the verb — the entry was waiting for this change
  both because the route had not landed and because `--acknowledge-review`'s life on `holosmith upgrade` was unsettled;
  it stays, as the hand path's word, while `holosmith update` never takes it.
- **Amended by ADR-0187:** the middle of that first bullet landed. "A candidate whose lock the image cannot build" is
  a refusal on the press — `409 stale_crate_set`, from the candidate tree's own `scripts/deploy.sh --check` — rather
  than an ending the run reaches once the gate has started. The disk this bullet names is still the script's own `df`
  before its gate, which a plan-time question does not move.
