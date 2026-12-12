# The deploy is a script; the binary is a server

The machine's lifecycle was five verbs: `install`, `server deploy`, `hub deploy`, `upgrade <artifact>` and `rollback`,
with a sixth, `update`, standing in front of `upgrade` as one pass of the gate. Each was a `clap` subcommand of the
artifact — so the thing that installs a machine's release tree is the release tree's own binary, the thing that
promotes a candidate is the binary it replaces, and the thing an operator runs after a `cargo clean` is a file they
have to keep somewhere. Every one of those verbs also had to be reachable with nothing on the machine but the binary,
which is why the unit and the config were rendered by Rust (`deploy::unit_text`, `config::render`) and why the
remote copy shipped an ELF and asked its `_ping` whether it was the right one.

This ADR moves the whole lifecycle to **`scripts/deploy.sh`**, a script in this repository, and leaves the binary as
what its name says: the server. The script owns install, repair, upgrade and rollback, in four **modes** it decides
from bytes; the binary's own verbs are the ones a running machine asks about itself — `doctor`, `smoke`, `drain`,
`status`, `image build`, `uninstall`. Nothing about the machine's files is decided by two programs any more, and the
paragraph at the top of the script is the whole contract: its usage, its modes, its phase lists, what it writes, and
its four exit codes.

## D1 — a repository script, and not the artifact

A verb in the artifact is a verb whose fix lands one release late: a deploy bug in release N can only be fixed by
release N+1, on a machine that release N cannot deploy. `scripts/build.sh` already refuses to be the product's
(ADR-0121) and `scripts/verify.sh` already is the gate, so the lifecycle joins them as the tree's third script: the
machine that deploys is a machine with a **checkout**, and the script it runs is that checkout's own bytes.

The three callers this is the right answer for:

- **an operator on the machine**, from a clone: `scripts/deploy.sh`, which is the same four modes;
- **a promotion from the browser**, whose job is the *candidate* tree's `scripts/deploy.sh --with-gate` — the tree that
  is about to be live is the tree whose deploy runs, so the promotion cannot run a deploy older than the thing it is
  promoting (`http::update`'s argv is the script, `--with-gate`, the report path, this machine's root and config, and
  the commit the press carried, and the word `update` is not in it);
- **a machine with no checkout**, whose operator carries the script to it — D6.

`scripts/` is not shipped: it is not in the artifact, it is not in `dist/`, and `uninstall` does not remove it. What a
machine's *release tree* holds is the binary and its digest, and a deploy is an act of the tree it deploys from. That
is the one shape both a checkout and a carried copy have.

## D2 — the mode is bytes, and no flag can force it

The script runs `readlink -f "$root/current/holosmith"` and compares. Four modes, and only one of them is an override:

| `current` resolves to | `--binary`'s bytes | mode |
| --- | --- | --- |
| nothing | — | **install** |
| exactly these bytes (`cmp -s`) | the same | **repair** |
| anything else | — | **upgrade** |
| — | — | **rollback**, which is `--rollback`'s alone |

**`cmp` is the repair test and the only one.** `readlink -f` resolves the whole chain, so a `current` that points at a
release which is no longer there answers nothing and the run installs; two paths holding the same bytes are one
release whichever name reached them, so a run through `current/holosmith`, from `dist/…` or from `~/Downloads`
classifies correctly and does not depend on which path was typed.

**The bytes compared are the ones the run installs, and a run that builds only writes them in its build phase.** So a
run that builds reads the mode **twice**: once from whatever `dist/` holds, which is what answers its first line, its
log and whether a gate is skipped, and once when the build has written the artifact it installs. The second reading is
not an exception to "the mode is bytes" — it is that rule applied to the file the run actually hands the machine. It
is also what keeps a promotion from being a no-op: `dist/` holds the *previous* build's bytes, so a checkout pulled
since the last deploy compares a stale artifact with the live release, reads `repair`, and would write the new binary
into `dist/` while the machine goes on serving the release it already had. A second reading that changes the answer
prints `deploy: mode: <mode>` again with its reason, because which of the four a run is, is the first thing an operator
reads. `--binary`, `--no-build` and `--dry-run` install bytes that are final before the run starts, so they read once;
that is also why a plain second run of an unchanged tree is still a repair: its build writes back exactly the bytes the
live release holds.

**A repair is what `install` used to promise.** The old `install` was the deploy plus the start, and its whole
recovery story was "run it again": a second run of the same tree reported every step `satisfied` and changed nothing.
That promise is now a mode with three phases — `build`, `preflight`, `health` — and none of them writes, switches,
enables or restarts anything: the tree already holds every file it would have written, so a repair's only output is its
own log line and the health phase's measurement that *some process of these bytes answers*. A repair that finds nothing
answering exits 1, which is the one failure a repair can have.

`--rollback` is the one mode nothing compares, because the machine is being asked to go back rather than to become
something: it installs nothing, writes no release and prunes none. It still reads the tree — which release `current`
names, which one is behind it by mtime — because those are facts about the tree and not about the artifact.

## D3 — four phase lists, and the gate is a phase

A run prints `deploy: mode: <mode>` and then one line per phase, `deploy: <phase>: <ok|changed|skipped|failed>`, and
the first `failed` ends it. Which phases a mode has **is** the contract, and the gate reads it back as words:

| mode | phases |
| --- | --- |
| install | `build preflight images tree release switch enable linger health full` |
| upgrade | `build preflight images smoke drain tree release switch restart health prune` |
| repair | `build preflight health` |
| rollback | `preflight images smoke drain release switch restart health` |

The lists are the old pipelines with the verbs' logic turned inside out, and three facts about them are decisions:

- **`--with-gate` leads with `gate`**, before any mode's own list: the candidate tree's own
  `scripts/verify-in-container.sh` in its own directory, after `df -Pk` has answered that ten gigabytes are free on
  that filesystem, with `HOLOSMITH_VERIFY_IMAGE` and `HOLOSMITH_BASE_IMAGE` removed from the environment it hands over
  so the wrapper composes the image tag from the tree. A tree that does not prove itself costs the machine nothing. It
  is a **phase** rather than a wrapper around the run so its line is read like every other phase's; the gate is
  `skipped` with its reason on a repair, a rollback and a plan, which have no candidate to prove — a repair only when
  its bytes are final, because a repair that builds may turn out to be a promotion once the build has run, and skipping
  the gate for that run would promote a tree nothing proved.
- **The build is hoisted out of the lists.** It is the first phase of every mode but the rollback, so the driver runs it
  once and then dispatches the rest, which keeps every list's words in the order the table gives them while letting the
  mode be read again from the bytes it wrote (D2).
- **A repair is not the upgrade's list minus things**: it is the three phases that measure a machine already holding
  these bytes — the build (an operator repairing a tree they have just pulled), the preflight, and the health poll.
- **A rollback has no `prune`**, because it deletes no release: the release it switches to is one the tree already
  holds, and the tree it reads on the way is the operator's evidence while they diagnose.

`ok` is a phase that found nothing to do, `changed` one that did something, `skipped` one that did not run or could not
finish its own work — the sentence says which — and `failed` one that stopped the run. A live run's last line is
`deploy: live: <control origin>`; a tree whose unit is not the one this account's manager loads is installed and not
started, and its own lines carry the commands that finish it, which is ADR-0091 D4's rule surviving the move.

## D4 — one switch-back, one poll, then give up; and four exit codes

A restarted release is polled for **twenty seconds**, not for `--wait`: the window a promotion has always given a
release it has just restarted (`promote::WINDOW`'s number, now `restart_window` in the script), and no flag moves it.
`--wait` is the drain's and a boot's — how long a drain may wait for the turns that are running, and how long an
install's or a repair's health phase may wait for a process to answer.

An upgrade whose poll runs out puts `previous_link` back **once**, restarts, polls once more, and says where the log
is; after that poll the run ends wherever the tree is. That is ADR-0082 D12's automatic switch-back and ADR-0083 D7's
"nothing is guessed a second time", in one function. A rollback does not switch at all: it has already moved the link
to the release the operator asked for, and a second guess would leave them unable to say where they are.

**Amended by ADR-0184:** the switch back moves the **config file** back with the link — the tree phase keeps the bytes it
found and `restore_config` puts them back before the restart, so the release being restarted is handed the file it was
serving — and an upgrade has the release `current` names load the machine's file at the `preflight`, refusing there
rather than at the switch back. The four phase lists are unchanged: the question is the `preflight` phase's and the
restore is the ending helpers'.

The health fact is unchanged: an answer counts when `name` is `holosmith`, `version` is the release's **and** `uptime_s`
is younger than the restart this run issued. That last clause is what makes the poll falsifiable, because every build
of this program answers the same version.

The exit codes are four, and they are the ones the gate's own script uses:

| code | word |
| --- | --- |
| 0 | the machine is live — or installed and switched with the commands that finish it named |
| 1 | a phase failed, a repair's health phase included when nothing of this version answers, or the gate refused the tree |
| 2 | this run could not happen here: a flag that has not landed, a missing artifact, a config named but absent, a gate that reached no verdict |
| 4 | an image build's pinned fetch did not answer — forwarded, because it is one fact at every layer (ADR-0111) |

**A gate's status becomes one of those four and never a fifth.** The map, which is `pass::Verdict`'s and the
wrapper's own:

| gate's exit | ending | this run's exit |
| --- | --- | --- |
| 0 | **verified** — the gate's `build` phase wrote the artifact this run promotes | 0, the run goes on |
| 1 | **refused** — the gate ran and the tree failed it | 1 |
| 3 | **stale crate set** — a host act, not a broken registry | 2 |
| 2, 125, 126, 127, 137, anything else, and a signal | **could not verify** — no verdict about the tree | 2 |
| 4 | **could not verify** — a build could not fetch a source it pins | **4**, forwarded |

3, 2, 125, 126, 127, 137 and a signal are all **2** because a gate that reached no verdict judged nothing: 3 is a
stale image and a host's work, 2 is the wrapper refusing to start, and the rest are `docker run`'s own. 4 stays 4
because ADR-0111 gives that code to every layer of one fact, and `server deploy`'s step 3 used to be one of them. The
gate's own status is in the line and in the report either way, which is where a reader who needs the difference looks.

## D5 — `--acknowledge-review` is gone

A promotion from the browser has required the gate and not a human's word since ADR-0110 D2, and a promotion from a
terminal required the word. Two requirements for one act is one too many, and the one to keep is the measurement: the
gate runs the candidate's own code and its `build` phase produces the artifact that gets promoted, so "the tree
passed" is a fact about the bytes while "somebody reviewed it" is a fact about a filename.

So `scripts/deploy.sh --with-gate` is the whole of the requirement, for the browser and for the hand alike. A run
without it is still a deploy — an install, a repair, a rollback and a deliberate upgrade of an artifact built on this
machine are all legitimate without a gate pass — and it is what `--no-build` and `--binary` name. What is no longer
possible is the thing the flag existed to prevent: a promotion that skipped the proof. There is no flag to skip it,
because the run that proves nothing is not a promotion; it is an upgrade of bytes you built.

## D6 — the remote copy is a tree of files, and the templates travel

**Five as of ADR-0148**, which made the candidate check a script the smoke phase runs and so a file the copy carries;
the paragraph below is this decision's own count.

`--ssh USER@HOST` copies **four files** to `"$HOME"/.cache/holosmith/deploy-<12 hex of the artifact's digest>/`, reads
all four digests back **there** with one `sha256sum`, compares them with the bytes that left, and runs the same script
as the ssh login's own account:

```text
<dir>/scripts/deploy.sh
<dir>/scripts/deploy/config.toml.in
<dir>/scripts/deploy/holosmith.service.in
<dir>/dist/<triple>/holosmith
```

(and, since ADR-0148, `<dir>/scripts/smoke.sh`).

That is the shape `repo_root` already derives from `BASH_SOURCE`, so every `$repo_root/…` the script reads resolves on
the target by the same rule as on a checkout, and the target is a checkout-shaped tree without a clone. **The templates
travel because the script renders from them**: the config and the unit are the tree phase's own output, so a copy of
the script alone would install a machine whose unit nothing could write. A tree that has lost one refuses here, before
a byte is sent, rather than on the target mid-phase.

The transport's other rules are ADR-0078's and unchanged: the target's `uname -m` is asked before a byte is copied so a
build for another machine costs one round trip; the copy is not `/tmp`, which is commonly `noexec`; `-t` is asked for
exactly when both ends are terminals; `--role` is the half the **target** installs (and `auto` is refused, because the
config that would answer it is the target's); and every line this side prints carries `deploy: ssh: ` so the target's
own phase lines can never be read as this machine's. What changed is only the shape of what travels: a script and its
two templates instead of an ELF and its `--binary`.

## D7 — the two capabilities this loses, named plainly

**The pre-promotion database backup no longer happens at all.** A promotion used to take
`VACUUM INTO backups/app-<ts>.db` over the read-only opener before the switch, keeping five (ADR-0082 D9,
`backup::Snapshots`). That type is deleted, and `db::Reader::snapshot` — the `VACUUM INTO` itself — has no caller in
the tree. No mode of the script takes a copy, the smoke run does not, and nothing replaces it: **a machine has no
recovery point for its database other than the copy its operator made**, and a script that switched a release onto a
database it never copied says nothing about it. An operator who wants one takes it by hand, stopped or drained:
`sqlite3 <data root>/app.db "VACUUM INTO '<somewhere>/app.db'"`, or `cp` of a stopped machine's `app.db`. That the
switch itself needs no restore is unchanged and is why this is a gap rather than a hole: expand/contract (ADR-0047)
is what makes putting `current` back safe across a migration. Recording it here is the whole of the fix — the
alternative, a script phase that shelled out to `sqlite3`, would make a command the product does not require into one
it does.

**The binary no longer renders the unit or the config.** `deploy::unit_text` and the tree phase that called it are
gone; `scripts/deploy/config.toml.in` and `scripts/deploy/holosmith.service.in` are the only renderers, and
`scripts/deploy.sh` is the only writer of both files. Two consequences worth stating rather than discovering:

- **The template is the only copy of the unit's bytes**, so a directive added to a unit by hand survives until the next
  run whose rendered bytes differ — and then it is replaced, exactly as before, because the tree phase writes the unit
  when the bytes differ and never otherwise. The unit's own lines are `scripts/deploy.sh`'s subject now; a Rust
  function that agreed with them is gone, so nothing can drift from the template but the template.
- **The config's text still comes from the binary's key table.** A machine that has a config file gets that file back
  from `config show` with three lines changed; a machine with none has nothing to resolve, and the template is the
  whole of it, rendered with the four values the run decided. Either way the phase ends by asking the binary to parse
  what it wrote (`config show` again, byte-compared with the file): a template that has drifted from the binary's
  `KNOWN_KEYS` is a failed phase naming it, because a config the binary cannot parse is a machine that will not boot.
  So the binary still decides the *values* and the template decides the *shape* of a fresh machine's file.

## D8 — one writer: the script writes, the binary reads

`paths::Root` is the binary's one resolution of the install tree and the config, and its header says what the module
is: the readers'. Nothing in the artifact writes the release tree, the unit or the config any more — `doctor`,
`uninstall`, `version` and the update route read them — and `scripts/deploy.sh` is the single writer of all three.
One writer means a tree that a reader can name without asking which program wrote it.

Two measurements keep it honest:

- **`ExecStartPre=<current/holosmith> doctor --quick`** refuses a boot over a tree the script could not have written
  and a database from a newer release, so a machine whose files disagree with itself does not come up. `doctor
  --quick --deploy` is that same list read the way the script's preflight asks for it: a held port, a wrong mode and
  an unresolvable `current` are what this run repairs, so they are remarks and the exit code answers only what it
  cannot repair.
- **The booting gate case.** `case_deploy_install` boots the unit the script wrote through a `systemctl` stand-in
  that parses the file and runs its `ExecStartPre` and `ExecStart`, then asks the endpoint that start answers — so the
  unit's bytes, the config the script rendered and the release tree the link names are measured as one run, on the
  machine, rather than asserted separately.

## What each of the eight ADRs now stands for

**Superseded, whole, by this one:**

- **ADR-0082** — "a promotion is one command, and its pipeline is the spec's order". The order survives (smoke, image
  build, drain, tree, release, switch, restart, poll, prune) and D1's verb, D2's privilege rule and review gate, D3's
  `version --json` candidate read, D5's unit rendering, D6's in-process smoke call, D7's drain client, D9's backup,
  D10's `VersionInfo` parameterisation and D11's poll constants do not: each is a script line, a script phase, or
  deleted. D9 is the one whose *capability* went with it (D7 above).
- **ADR-0083** — "a rollback is the release tree's own order plus the promotion's restart". The order is `release`'s
  and unchanged (`Release::history` by mtime, `older_than`, `--to TAG`); the verb, its `--wait`, its loud ending and
  its `promote::poll`/`restart_and_poll` are the script's `rollback` mode now.
- **ADR-0094** — "a deploy plants the binary it is running". The tree/`current`/live-release shape is the script's
  tree and release phases; what is superseded is the sentence that a *deploy* plants bytes at all — the script installs
  the artifact a build left (or `--binary` names), which is a file the run did not produce and did not have to be.
- **ADR-0110** — "a promotion is a pass of the gate in a transient unit". D1 (the tailnet is the authority), D3 (the
  candidate is a clean `master`), D4 (the transient user unit and its `UMask`) and the correctness-not-safety section
  all stand, and `update::start` is unchanged. D2's gate is the script's `gate` phase and D5's image argument is the
  wrapper's default now that the tree it runs from composes its own tag; the verb it describes (`holosmith update`) is
  gone, and the route names no verb at all.

**Amended:**

- **ADR-0056** — "the deploy is a list of steps, each a read and an apply". The step/read/apply split and its
  vocabulary survive as the script's phases and its four words; the seven numbered steps, the `satisfied`/`needs`
  report and the `Report` type are gone with the verb. Its `--root` rule is the script's `--root`.
- **ADR-0084** — "the release tree keeps a count, and says which release is running". Everything stands except who
  runs the prune: `keep_releases`, the floor of 2, the reservation of the live release and the one behind it, and a
  prune that cannot delete being a warning are unchanged; `Release::prune` went with the verb, so the rule is
  `scripts/deploy.sh`'s upgrade mode's last phase instead of a verb's step 8, reading the order `Release::history`
  gives.
- **ADR-0092** — "progress is stderr and the verdict is stdout". The split stands and is the script's: phase lines on
  stdout, `--verbose`'s child output and the pre-gate notice on stderr. `crate::progress::{Progress, Silent,
  Announce}` is deleted — the script *is* the announcer, and its label prefix is `deploy: <phase>:`.
- **ADR-0058** — "the service, the keys and the origins are three more reads and applies". Its VAPID rule, the unit's
  bytes, the `tailscale serve` pair and the `perms` check all stand and are the script's tree, enable, linger and
  preflight phases; what is amended is that the *steps* they were numbered as are gone, and that the VAPID pair is
  still one writer (`holosmith key vapid`, which the tree phase calls) with no second path to it.

## What this does not measure

- **No systemd.** Every restart is a child, and the gate's stand-in parses the unit file and starts what it names. A
  real manager booting a real release is a demo, not a case — the same limit ADR-0082 recorded.
- **The backup gap is not measured, because there is nothing to measure.** No case asserts a database copy before a
  switch, and none can: no mode takes one.
- **`--with-gate`'s green arm runs no real gate.** The case's stand-in answers the nine statuses and records its argv,
  working directory and environment; a real `scripts/verify.sh` inside a deploy is what `holosmith update` did before
  this change and what a promotion does in production, and it is three quarters of an hour no case pays.
- **`case_web_update` measures wherever its two guards pass, and a `SKIP` says which one did not.** The case drives the
  route's promotion end to end — a `POST`, the transient unit, the candidate tree's own `scripts/deploy.sh --with-gate`
  and the report a **restarted** process reads back — and two of the paths that promotion writes are container mount
  sources: the smoke run's root at `<data root>/smoke`, and `<data root>/run/drain.sock`, which `AF_UNIX` caps at 107
  bytes. The root has to be both short enough for the socket and a path the daemon resolves, and off a checkout those
  cannot hold together: a checkout this deep plus `data/run/drain.sock` is over the cap, and a `mktemp -d` under `/tmp`
  names a different directory on each side of `scripts/verify-in-container.sh`'s container — which is why the wrapper
  names its work root under `/var/tmp` and mounts it at that same path (ADR-0169). So
  the case audits both — `unix_socket_fits` for the socket, `daemon_sees_mount` for the mount — and prints a `SKIP`
  naming the depth or the daemon's own sentence. Where both pass it measures, and a host run is the shape both guards
  were measured passing in when this was written. What covers its subject in the container shape is
  `case_deploy_with_gate`'s (the script's gate phase, its nine statuses and every ending's report, over a config whose
  `docker_host` names nothing) and `tests/update_api.rs`'s (the two handlers' own shape).
  **Amended by ADR-0169:** the work root is now one short name both namespaces share, so the paths this case hands the
  daemon are paths the daemon resolves in the wrapper's container too; `daemon_sees_mount` is the measurement an
  in-container run owes, and the two guards stay because they are the measurements that say so. That run was made by the
  change ADR-0169 records: `scripts/verify-in-container.sh --no-build` printed `ok case_web_update` and ended
  `verify: 2461 assertions, ok`, so this case now measures on the path that decides a promotion — ADR-0169 D4 has the
  evidence.
- **A machine with no checkout has no measured path beyond `--ssh`.** The copy is measured over a stand-in `ssh`; an
  operator's `scp -r scripts dist/ other:` is the same tree by another route and is nobody's case.

## Consequences

- `paths.rs` is a new module and the binary's whole relationship with the install tree: `Root::resolve`, the unit's
  path, the release tree and the running tag. `doctor`, `uninstall`, `version` and `http::update` read it; nothing
  writes it.
- The verbs `install`, `server deploy`, `hub deploy`, `upgrade`, `rollback` and `update` are deleted from `clap`, from
  `main`'s dispatch and from every doc that named them. `tests/deploy.rs`, `tests/install.rs`, `tests/rollback.rs` and
  `tests/remote.rs` are deleted with them; `tests/paths.rs` and `tests/release.rs` cover what is left.
- `deploy`, `promote`, `pass`, `rollback` and `remote` are deleted modules. What a reader of this tree still needs from
  them is in `release.rs` (the tree, the order, the switch, the digest), `update.rs` (the transient unit that lets a
  promotion outlive the restart it performs), `doctor.rs` (`--deploy`'s reading) and the script's own header, which is
  the specification of a run.
- `--report` writes the object `GET /api/update` answers: `state`, `since`, `candidate`, `gate`, `artifact`, `steps`
  and `detail`, seeded `running` before the first phase and ended with one of `live`, `refused`, `could-not-verify` or
  `failed` — `failed` is a phase that stopped the run, and it is the ending an exit 4 carries too, because a caller polls
  the file and not the child's code. A report is written on every ending, because a caller polls the file and not a
  terminal.
- `scripts/deploy.sh` is the subject of seven gate cases (`case_deploy_install`, `_repair`, `_upgrade`, `_rollback`,
  `_dry_run`, `_with_gate`, `_ssh`), and the failed-poll arm spends the script's fixed twenty seconds as its cost.
