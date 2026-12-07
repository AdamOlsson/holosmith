# Holosmith

A single-operator system that runs coding agents in containers on machines you own, and lets you drive them from a phone.

## Language

### Machines and roles

**Machine**:
One computer running the `holosmith` binary.
_Avoid_: Node, box (not for a machine: the rectangle on a session's screen is the **Box**), instance

**Machine name**:
What a **machine** calls itself in a **Notification**'s payload: the `machine_name` config key, `local` by
default — the reserved word that means *the machine whose page this is* (see **Local**). Two consumers and one value:
`push::Payload::host`, which is the word a phone shows (`Holosmith · workshop`) and the segment a tap's path is built
from (`/hosts/<name>/sessions/<id>`), and `/api/health`'s seventh key, which is how a page labels its own row and how a
hub reads a peer's claim through the hop. On a multi-machine deployment it is the **same string** as the hub's
registry row for that machine (`hosts.toml`), because the tap's path is a registry name one hop later; a mismatch is
`404 unknown_host`, not a silent wrong page.
_Avoid_: Hostname (that is a row's `url`), node name, display name

**Preflight**:
The checks a machine must pass before it can run a **session**: the Docker daemon answering `_ping` on
`docker_host`, git 2.38 or newer, and `min_free_gb` free on the data root. Each answers a **finding**, and its
failures are sentences that name the fix, printed by `serve` at startup (which then refuses) and by `doctor`.
A check that cannot run — an `ssh://` daemon, a missing `git` — is a complaint rather than a pass. **Amended by
ADR-0044:** the network **self-test** is a fourth check with a different rule — "could not run" is one `warn`
and the boot continues, because it needs a container rather than a command. **Amended by ADR-0054:** a finding
is one value with two arms, so the preflight reports passes as well as failures and `serve` prints the failing
projection of it. **Amended by ADR-0068:** the disk check's *measurement* moved to `disk` and two more
readers use it — the create and the resume, which answer `507 disk_floor` — while the four sentences here stay
the boot's and `doctor`'s, because an operator who taps *create* is not reading a startup check.
Its machine names are `preflight::{check, report, check_with, report_with}`, `Finding`,
`Outcome`, `Complaint` and `Check`.
_Avoid_: Sanity check, health check, smoke test (a **preflight** is not `doctor`, which is the command that
prints one)

**Role**:
Which parts of the system a machine runs: `hub`, `server`, or `both`.
_Avoid_: Mode, type

**Server**:
A machine that runs sessions. Has Docker, git and a projects root.
_Avoid_: Worker, agent host, runner

**Deploy**:
The machine's whole lifecycle, as one command: `scripts/deploy.sh`, a **repository script** run from a checkout —
the binary is the server and never its own installer (ADR-0134). The run decides one of four **modes** from bytes, and
no flag can force it: a `current` that resolves to nothing **installs**, one holding exactly these bytes **repairs**,
anything else **upgrades**, and `--rollback` goes back one release without installing anything. Each mode is a list of
**phases**; it writes the **root**'s tree, the config and the user unit, and it never escalates — the two
`systemctl --user` commands it prints are the operator's own. `--dry-run` prints the plan and writes nothing (log
included), and re-running is the whole recovery. A run on another machine is `--ssh` (**Remote deploy**), and the whole
of what a promotion adds is `--with-gate`. Its machine names are `scripts/deploy.sh` and `paths::Root`, the latter for
the readers — the script is the tree's only writer.
_Avoid_: Setup, provisioning, bootstrap, onboarding, install (there is no such verb), deploy half (a run's `--role`
is the half it installs), install tree (that is the **root** and the **release tree**)

**Service user**:
Retired. `holosmith` was the system account a machine ran `serve` as and the owner of its **root** (ADR-0086), and
ADR-0088 deleted it together with every command that made it: a **machine** is the operator's own account — one uid,
no `useradd`, no `chown` and no `sudo -u`. A sentence that needs one is describing the shape ADR-0088 replaced.
_Avoid_: Service account, holosmith user, deploy user, run-as user

**Root**:
The one directory a machine's Holosmith state lives in: `HOLOSMITH_ROOT`, default `~/.local/share/holosmith`, 0700 and
owned by the account that runs the daemon — the operator's own, because a machine is not a service (ADR-0088). It
holds three children — the **data root**'s directory, the **release tree** and the `projects` the sessions are made
from — so it is one path to back up and one to delete, and the config is deliberately not one of them: it is
`~/.config/holosmith.toml`, because that is the one file in an install a person edits, and the root is the state a
backup carries. `--root DIR` is the same value's flag form: the tree the gate or an operator owns, not a second
privilege mode. The unit's `ExecStart` names the config explicitly, so the daemon never resolves `~` and never decides
the root from who ran it. These two paths are the build's: the root's default and the config's place are ADR-0088's.
_Avoid_: Install dir, home dir, prefix, install tree (when the whole root is meant — say root)

**Hub**:
The single entry point you open in a browser. Forwards requests and previews to servers. Runs no sessions.
_Avoid_: Controller, orchestrator, gateway

**Hub deploy**:
Retired. `holosmith hub deploy` was one **deploy** half of the six-step verb: steps 1, 2, 5 and 6, with the images and
the proxies `skipped`, because a hub runs no containers. A hub is a `deploy` run whose role is `hub` —
`scripts/deploy.sh --role hub`, which skips the images phase for the same reason — and there is no second command to
learn (ADR-0134).
_Avoid_: Hub install, hub setup, `server deploy --hub`

**Deploy half**:
The part of a machine one `deploy` run installs, and `--role`'s four words: `auto` (the config's own role, which is
what an install asks for), `server` (**all six**, the three proxies and the two images) or `hub` (no images, because a
hub runs no containers), and `both`. A run **unions** its half with the role the config already carries and writes the
union into the config file the tree phase installs, so a `--role hub` run after a `--role server` one — in either
order — leaves a machine whose config says `both`; nothing is refused over a role. The preflight asks its checks about
**the half this run installs** rather than the union, which is why a `--role hub` run asks no Docker and no git question
even on a `both` machine, while the unit follows the **union** because a unit describes the machine that will boot. Its
machine names are the script's `resolve_half`, `role_after` and `union`'s rule.
_Avoid_: Partial deploy, role upgrade, half-install (a **Role** is what a machine holds; a deploy half is what one run
adds to it)

**Deploy report**:
The JSON object `scripts/deploy.sh --report PATH` writes and `GET /api/update` answers: `state`, `since`, `candidate`,
`gate`, `artifact`, `steps` and `detail`. It is seeded `running` before the run's first phase and ended with `live`,
`refused` or `could-not-verify`, written whole to a temporary name and `mv`ed into place, and written on **every**
ending — because the caller is a page polling a file across a restart and not a terminal. The route relays the file's
bytes rather than re-typing it, so a report an older release's job wrote stays readable.
_Avoid_: Report (the old per-step terminal report is gone), run record (that is the gate's), output, log, summary

**Phase line**:
One line per phase, on **stdout**: `deploy: <phase>: <ok|changed|skipped|failed>`, after `deploy: mode: <mode>` and
before the closing `deploy: live: <origin>`. The words are four: `ok` a phase that found nothing to do, `changed` one
that did something, `skipped` one that did not run or could not finish its own work — the sentence says which — and
`failed` one that stopped the run. Which phases a mode has **is** the contract: a gate case reads the words back in
order. A phase's own detail — the read's sentence, a tally, the gate's `SKIP` count — is the rest of its line.
_Avoid_: Step, mark, report line

**Progress line**:
What a run says **while** it works, on **stderr**: `--verbose`'s every child's argv and output, and the one sentence
before a gate that will take three quarters of an hour. Everything a run concludes is on stdout and is a **phase
line**; a reader who redirects `2>` keeps the record and loses the narration (ADR-0092).
_Avoid_: Log line, status line, output (a progress line is never part of the run's record)

**Host registry**:
Every entry point a machine may send a request to: one row per host, keyed by the **name** the operator gives it, which
is the row's identity — so registering a machine twice replaces its row rather than adding a second. A row holds the
**origin** it answers on (scheme, host and port; never a path), its **reach** (`reachable` or `unreachable`), the
`version` the last answer reported, the sentence a failed probe gave (`last_error`), when anything last asked
(`last_checked_at`), and where its **preview** listener answers (`preview`, an origin the probe reads out of that
machine's own health answer and no caller may supply). A machine's own row is the one whose origin is its **control
origin**; every other row is another machine's. Its table is `hosts`, its routes are `GET`/`POST /api/hosts` and
`DELETE /api/hosts/{name}`, and its machine names are `hosts::{Host, Reach, register, merge, probe}`.
_Avoid_: Host list, node table, inventory

**Hosts seed**:
An optional file, named by `hosts_seed` and copied to every machine, that seeds the host registry so the lists stay
aligned: `[[hosts]]` tables of `name` and `url`, read at startup and merged so the file wins on a name while a row it
does not mention survives. It is **not** filtered by the registration's host rule — it is on the machine's own disk
and as trusted as the config — where `POST /api/hosts` is, because that one exists for values arriving over a
network. A missing file is one warning and no rows; a malformed one merges nothing at all.
_Avoid_: Config sync, inventory

**Host probe**:
The one `GET /api/health` a machine makes to a registry row: `openssl s_client` for an `https` origin, a plain socket
for an `http` one, one deadline for the whole exchange, and **never a redirect followed** — an answer that is not a
Holosmith health payload is a refusal rather than a host that is merely away. Its machine names are
`hosts::probe::{ask, Outcome, PROBE_TIMEOUT}`; it happens at registration and at startup, and there is no timer that
repeats it.
_Avoid_: Health check, ping, uptime check (a **self-test** is this machine testing its own isolation, and a
**preflight** is a check that must pass before a session starts)

**Machine trust**:
The rule that decides which machines may drive this one: a call is served only when the **address** its connection came
from is the LocalAPI's own answer about a machine listed in `allowed_hubs` — never a header the caller supplies. The
identity is the node's **short machine name** (`hub` out of `hub.tail1a2b.ts.net`), because that is the name the
registry keys rows by; the tailnet **login** is the owner and is identical on every node, so it is deliberately not the
comparison. Three arms decide it: an **empty `allowed_hubs`** verifies nobody (Tailscale's ACLs are then the only
control — the spec's documented fallback, and the default), a peer at `127.0.0.1`/`::1` is this machine's **front
door** (what `tailscale serve` connects from) and costs no whois, and every other address must whois to a listed node.
An identity that cannot be read is a **refusal**, because an unread identity is not an identity. **What it cannot see,
it does not claim:** `tailscale serve` (a deploy's `enable` phase mirrors both origins) dials the origin's local
target, so a call published that way
arrives from the front door and the rule there is the tailnet's ACLs plus **Owner** — the whois check governs a machine
whose control origin is its listener's own tailnet-reachable address (ADR-0075 D10). Its machine names are
`trust::{Trust, admit, Admitted, Refusal, whois, identity, front_door}`, `Tools::tailscale`, and the shell word
`tailscale whois --json <ip>`.
_Avoid_: Authentication, authorization, ACL (an ACL is the tailnet's, and it is what applies when the list is empty), hub
check

**Reach**:
Whether a host answered its own health payload the last time anything asked: `reachable` or `unreachable`. A host that
does not answer is **unreachable with the sentence it failed with**, and the row stays — an unreachable row is a fact
about a machine, not a reason to forget it. The probe asks `GET /api/health` once, over `openssl s_client` for
`https` and a plain socket for `http`, and never follows a redirect: an answer that is not a Holosmith health payload
is a refusal (`not_holosmith`), not an unreachable machine.
_Avoid_: Status (a session has a state), health, uptime, online

**Local**:
The host name a server uses for its own sessions — and, as a **reserved name**, one no host registry row may take,
because a registered host called `local` would make every forwarded path ambiguous. A **local row** is a different
thing with the same word: the registry row whose origin is this machine's control origin, which is the one row a
delete refuses while this machine has live sessions.
_Avoid_: Self, here, thisbox

**Forwarded request**:
One API call a **hub** relays to the machine that owns the session: `/api/hosts/<name>/<rest>` reaches that machine's
own `/api/<rest>`, and the answer — status, headers and body — is the peer's, not the hub's. The hub **authors** the
call it makes (`Host` and `Origin` are the peer's own origin, `X-Holosmith-Client: 1`, the caller's `Content-Type`,
`Idempotency-Key` and `Last-Event-ID` verbatim) and it is answered only when the machine's role forwards at all. It is
bounded at the reply's **head** — 5 s, or 60 s for a merge, a publish and a delete of one session — never on the body,
because a stream has no end. A path naming `local` is a `308` to `/api/<rest>` rather than a hop, and `/api/hosts/…`
is never relayed: one hop is the whole promise. Its machine names are `forward::{request_head, Reply, Framing,
BodyStream, Link, TIMEOUT, SLOW_TIMEOUT, Forwarding}`, `http::forward::respond`.
_Avoid_: Proxy request, tunnel (a **preview** is the byte tunnel; this one is parsed and re-framed)

**Preview forwarding**:
One **preview** request a hub relays to another machine's preview listener (`/<name>/<id>/<rest>` → that machine's
`/local/<id>/<rest>`), **including WebSocket upgrades**, as bytes: the hub does not read what a dev server emits, so a
chunked body, an event stream and a `101` cannot be mangled. The peer's own preview origin — its `preview_origin`,
learned from its health answer and stored on its registry row — is what the forwarded `Host` and `Origin` say, and the
`Origin` matters twice: the peer's listener accepts an upgrade only from the origin it serves. A row with no preview
origin refuses the hop with a sentence naming the probe rather than dialling a guess.
_Avoid_: Preview proxy (the proxy is the container on the session network), tunnel routing

### Configuration

**Config**:
The single TOML file of machine settings that the binary reads at startup: role, addresses, roots, limits and allow-lists. It never holds a credential.
_Avoid_: Settings, preferences, env

**Config source**:
Where the running config came from: the config file, or the built-in defaults when no file exists at the path that was tried. `config show` prints it on its second line.
_Avoid_: Config origin, mode, fallback

**Data root**:
The directory holding everything the binary writes: the database, session directories, backups and the secrets file —
`<root>/data` by default. Its machine name is `data_root`. It is deliberately not the whole **root**: `config`
refuses a `projects_root` at or inside it, so the repositories and the release tree sit beside it, and "delete the
data" never deletes a repository.
_Avoid_: Data dir, state dir, home

**Projects root**:
The directory holding the git repositories that sessions are created against, deliberately outside the data root — the two compared lexically, with `.` and `..` folded — so that no path this file can spell puts a repository inside the data. A symlink that points back into the data root is the operator's responsibility. Its machine name is `projects_root`.
_Avoid_: Project root, workspace, repos dir

**Secrets file**:
The file at `<data>/secrets/keys.toml`, mode 0600, holding the provider API keys that the key proxy uses
(`[providers]`), the **tool keys** this machine holds (`[tools]`), and the per-session dummy keys it validates
(`[sessions]`). The config loader never reads it; `hs_key` is the only container that mounts anything of it, and what
it mounts is the **directory**, because the file is written by rename and a file mount would pin the old inode
(ADR-0050).
_Avoid_: Keys config, credentials file

**VAPID keys**:
The machine's Web Push key pair at `<data>/secrets/vapid.toml`, mode 0600 inside the 0700 secrets directory: two
unpadded base64url strings, the 65-byte uncompressed P-256 point with its leading `0x04` (87 characters) and the
32-byte private scalar (43). `scripts/deploy.sh`'s tree phase writes it **once** — through `holosmith key vapid`,
the one writer — and never regenerates it: absent is the
only state that generates, and a present file that is not a pair is a failed phase, because regenerating would stop
every push subscription made against the old pair — and it holds no configuration: a JWT's `sub` claim is the
consumer's. Its machine names are `vapid::Pair` and `vapid::VAPID_FILE`.
_Avoid_: VAPID credentials, push keys (and not the **secrets file**, which is the provider-key store `key set` owns
and no deploy generates)

### Sessions and turns

**Project**:
A git repository on a server that sessions are created against: a directory directly inside the **Projects root**, addressed by its own name. `holosmith project add <url>` clones one there under the name the URL's last segment gives (less a trailing `/` and `.git`), which is the string a create asks for, and `holosmith project list` prints the ones that are there. Its machine names are `projects::name_from_url`, `projects::name_is_valid` and the command `commands::project`.
_Avoid_: Repo, workspace

**Session**:
One unit of agent work: one worktree, one container, one agent process, one id. The id is 16 lowercase hex characters generated by the database, and it is what the branch `agent/<id>`, the container `s_<id>`, `<projects>/.worktrees/<id>` and `<data>/sessions/<id>/` are all built from.
_Avoid_: Task, job, run, conversation

**Create**:
One `POST /api/sessions` request: it validates the body, writes a `starting` row and answers 202 with it. Provisioning happens after the answer, never inside it.
_Avoid_: Start, launch, new session, create session

**Idempotency key**:
The `Idempotency-Key` header a create carries, stored verbatim in the unique column `client_key`: two creates with one key are one session, and the repeat is answered with the same one.
_Avoid_: Client key, request id, dedupe token, idempotency token

**Sessions screen**:
The page the operator works from, at `/`: the machine's health, the sessions held **by each machine** with each one's
state and last activity, and — where this machine runs sessions — the form that creates one. Its groups are one
answer per machine (`GET /api/sessions` for this one, `GET /api/hosts/<name>/sessions` for every **host registry**
row), so a session's owner is the heading above it, and a machine that answered nothing is a group whose body is the
refusal's sentence — never an empty list. A machine whose **role** forwards nothing has one group, its own, and one
sentence saying so. Its states arrive as `session.status` frames, so the page holds no state of its own. Each row
carries its session's **delete**: a trash button behind one confirmation in a pop-up, and an accepted delete leaves
the row `deleting`, with the answer's `kept` sentence under its facts, until the next read (ADR-0133).
_Avoid_: Dashboard, home page, console, session list page

**Session screen**:
The page for one session: the session's **terminal** in a **pane** this machine owns, and the chrome the terminal does
not draw — a way back to the **sessions screen** in the head, the state badge with its reason, the meta row with the
**preview** link, the **Changes sheet**, the **terminal keys** under a live pane, and the retiring **transcript** below
them (ADR-0143). Where the session has no terminal behind it — `starting`, `stopped`, `error`, `deleting` — the
**Box** says why in a sentence and offers the **resume** where the table has one, and the recorded screen the route
still serves is drawn under that sentence (ADR-0145). It composes no keystroke and no prompt of its own: there is no
prompt box, steering is typing, and **abort** is Ctrl-C — the three requests it still posts are the **Changes sheet**'s
own actions, plus the **resume** its **Box** offers; a delete is asked for and confirmed on the row, never here. Its path
names the **machine that owns the session** — `/sessions/<id>` for this one and `/hosts/<host>/sessions/<id>` for
another's — so a reload lands on the same machine's terminal and every request the screen makes is made against that
name. Its first answer is `GET /api/sessions/:id` (through the hub's prefix when the session is a peer's) and everything
after that arrives on the session's stream; the path is read from the address, not from a router. The page does not
scroll: the pane scrolls its own scrollback and the **Changes sheet** its own body.
_Avoid_: Detail page, viewer, session viewer

**Computers screen**:
The page that lists the machines, at `/computers`: one card per machine with its name, origin, **role**, version,
**reach**, when anything last asked, and its live and stopped session counts; the form that registers a machine
(`POST /api/hosts`, whose refusal is shown as the API's own sentence — without its code for `bad_host_name`,
`bad_host_url` and `not_holosmith`, because those are sentences about a value the operator typed) and the remove
affordance (`?force=true` for a `409 host_busy`). Nothing on it is stored: for every machine but this one, role,
version and uptime come from one forwarded `GET /api/hosts/<name>/health` and the counts from one forwarded
`/sessions`, folded by `status` — `live` is `starting`/`running`/`idle` and `stopped` is every other state. This
machine's own card is drawn from the health answer the page was served by and one local `/sessions`. A machine that
does not answer is a card with the refusal's sentence and a `—` count, never a zero; a version that differs from this
build's is one sentence, never a refusal; and where this machine's **role** forwards nothing, every other card says
that instead of asking. This machine is always the first card, and its own start form appears only where `role` is not
`hub`. Its
rules are `web/src/transcript.ts`'s functions — among them `apiPath`, `hostRef`, `sessionCounts`, `skewNote`,
`reachText`, `lastCheckText`, `hostFailure` and `createOffered` — with tests in `web/test/transcript.test.ts`, and its
DOM is `main.ts`'s `computersSection`. This machine's own card carries one sentence and a link to the **Service
screen**, and nothing else about the service: what is running is a card's fact, and a promotion's job is a screen's.
_Avoid_: Machines page, hosts page, fleet view, nodes

**Service screen**:
The app's screen for **this** machine's own service, at `/service`: the version it is running, whether it is
**draining**, the **candidate** (`master`'s commit and tag, or the refusal's own sentence when there is none), one
promote button, and the job — its last lines while it runs and its ending when it stops. It is a screen of its own
rather than a card on the **Computers** screen even though that one owns "what is this machine running" for every
machine, because a promotion's job prints for about 45 minutes and its lines do not fit in a card: this machine's card
carries one sentence and a link here instead. The button is drawn and disabled rather than hidden, with the sentence
that says why (a hub, a job already under way, a draining machine, or the API's own refusal — `promoteOffered`'s rule,
and the same shape as every other offered action's), and the wait is stated **before** the press; a press sends the
commit the page rendered, so a `master` that moved while the page was open is a `422` and not a promotion nobody saw.
Its two reads are `GET /api/update/candidate` and `GET /api/update`, the second polled while a job is under way; a
report whose `since` is before the press's own `202` is the previous run and is not rendered as this one.
Its rules are `web/src/service.ts`'s — `promoteOffered`, `candidateText`, `endingText`, `jobHead`, `jobLines`,
`isThisRun` — with tests in `web/test/service.test.ts`, its DOM is `main.ts`'s `serviceSection`, and its path is
`push.ts`'s `SERVICE_PATH`. A `hub` has no service of its own: it answers `GET /api/update/candidate` `403`, and
`GET /api/update` `404` until a job of this release has written a report.
_Avoid_: Update screen, deploy screen, promote page, release page

**Terminal keys**:
The row under a session screen's **pane**: Esc, Tab, Ctrl, the four arrows, and the key that asks the pane for the
on-screen keyboard again. They are keystrokes and not a second input path — a key puts the same byte into the same
stream a finger would, through the pane's own `onData` — and they are drawn only for a session this machine owns,
because a key writes into the pane and a peer's session has none here (ADR-0143). Their rules are `web/src/keys.ts`'s
and are tested with no DOM: what one key sends — an arrow is `ESC [ A` normally and `ESC O A` while a program asked for
application cursor keys, which the pane is asked for at the moment of the press — and what a **sticky Ctrl** does.
_Avoid_: Keyboard toolbar, key bar, shortcut bar, soft keyboard

**Sticky Ctrl**:
The **terminal keys**' one state: the Ctrl button arms it, and the next keystroke is turned into that keystroke's
control byte — `c`/`C` → `0x03`, which is Ctrl-C and the byte a terminal's line discipline turns into `SIGINT`; `[` →
`ESC`; `?` → `DEL`; any letter → `0x01`–`0x1a`. A phone keyboard produces letters and no control byte, so a chord has
to be armed and spent rather than held. It is spent by every keystroke, including one with no control form (which is
sent as it was typed rather than swallowed), and a key **button** lets it go and sends its own sequence untransformed.
Its machine names are `Ctrl`, `controlByte` and `sequence` in `web/src/keys.ts` (ADR-0143).
_Avoid_: Ctrl lock, modifier, meta key, chord

**Turn**:
One prompt-to-settled cycle inside a session.
_Avoid_: Request, message, exchange

**Turn runner**:
The background work one prompt becomes: it touches the session's last activity, asks the backend to run
the turn, and then takes the session out of `running` — `agent_settled` on a normal finish,
`unexpected_exit` on a failed one. Its machine name is the `Turn` type in `crates/holosmith/src/turn.rs`.
The backend emits the turn's events; only the runner and the state function move the session's state.
_Avoid_: Turn loop, task, executor, agent loop

**Turn boundary**:
The pair of events that brackets a turn in a transcript: `turn.start` when it begins and `turn.end` when it ends. The event kinds are their machine names, and a turn's number on screen is counted from the `turn.start` events a client has seen.
_Avoid_: Turn marker, divider, separator

**Prompt**:
Starting a turn.
_Avoid_: Send, message, ask

**Steer**:
Adding guidance to a turn that is already running. A steer changes no state: it is recorded as a `turn.steer` frame carrying the guidance, and the block a transcript draws for it is the frame's own — a steer has no message id, because no later frame continues it.
_Avoid_: Interrupt, inject, redirect

**Abort**:
Ending a turn early. For a session whose agent is on a **terminal** the operator's path is Ctrl-C, one byte the line
discipline turns into `SIGINT` for the program that owns the pty, and no request is made at all; the **abort ladder**'s
rung 2 is what ends a turn nothing can type into — a delete, the **session disk cap**, the **token budget** — through
`Ladder::end_turn` (ADR-0143).
_Avoid_: Cancel, kill, stop

**Abort ladder**:
The two-rung routine that ends a turn which will not end itself: rung 1 clears the agent's queue and then asks it to abort; rung 2 is reached when the row is still `running` after the grace, and kills the container and records the reason. Its machine names are the `Ladder` type and its two entry points: `Ladder::climb` (the rungs and then the way back, so rung 2 resumes the session at once) and `Ladder::end_turn` (the rungs alone, which is what a delete climbs, because resuming a session that is being removed would provision a container in order to delete it). The reason rung 2 records is the caller's — `forced_abort` for an abort, `deleted` for a delete, the token budget's and the **session disk cap**'s own words (`budget_exceeded`, `disk_quota`), and any other free-form word a caller passes — `turn_timeout` is one, and no policy of this build writes it any more (ADR-0141). It ends **the turn it was asked about and no other**: a climb carries the row's **turn generation**, and one that arrives after another turn has taken the row answers `Ending::Superseded` and does nothing.
_Avoid_: Kill path, escape hatch, force stop, cancel chain

**Turn generation**:
Which turn a session row is running: a counter the prompt bumps as it takes the row, so a routine that outlives the turn it was asked about — above all the **abort ladder** — can tell "the row is mine" from "the row is somebody else's". It is a row fact and not part of the session object the API answers, the way `expected_stop` and `last_seq` are. Its machine names are `sessions.turn_generation` (migration `0008`), `TurnGeneration`, `SessionTurn` and `SessionRepository::turn`, which reads the state and the generation in one statement.
_Avoid_: Turn id, turn number, epoch, attempt

**Rung**:
One numbered step of the abort ladder, as spec item 16 numbers them.
_Avoid_: Stage, level, attempt

**Turn timeout** (retired):
The deadline a single turn used to have: `turn_timeout_min`, after which the turn was ended through the
**abort ladder** with reason `turn_timeout`. It retired because it lost its subject (ADR-0141): a session's
container runs pi on a **Pty**, nothing says when a program finished a piece of work, and a served session
has no turn for a clock to be per-turn about. What bounds a session that prints nothing is the **idle
stop**'s quiet rule, and `turn_timeout` survives only as a free-form reason word any climb may record — so
`turn::timeout`, `turn::TURN_TIMEOUT` and the key itself are gone, and the word's one machine name left is
`push::TURN_TIMEOUT`, the notification kind the watcher passes it through as.
_Avoid_: Timeout, watchdog, expiry, kill timer

**Grace**:
The span rung 1 gets before rung 2 fires: the config key `abort_grace`, ten seconds unless the file says otherwise. It is the ladder's only number, and `0s` is refused because a ladder with no grace is rung 2 with extra steps.
_Avoid_: Timeout, patience, deadline

**Agent settled**:
The moment the agent has finished everything for the current turn and is waiting for input.
_Avoid_: Idle, done, finished

**State**:
One of `starting`, `idle`, `running`, `stopped`, `error`, `deleting`. Its machine names are the `sessions.status` column and the `Status` type. The legal moves between states are the transition table, and no production code changes a state outside the one function that applies a row of it — a create's first state is the table's own `none` row, read rather than spelled again.
_Avoid_: Status code, phase

**Trigger**:
The cause of one state change, one per row of the transition table: `create_accepted`, `pi_ready`, `provisioning_failed`, `prompt`, `agent_settled`, `abort_completed`, `abort_ladder`, `evict`, `idle_stop`, `drain`, `resume`, `unexpected_exit`, `pi_exit`, `delete`, `crash_recovery`, `disk_quota`, `expire`. Its machine name is the `Trigger` type.
_Avoid_: Event, action, cause, command

**Transition**:
One legal state change: a from, a trigger and a to, held as data in the transition table. Its machine name is `Transition`, and the one function that applies one is `Transitioner::apply`, which persists it and then emits its `session.status` event.
_Avoid_: Move, step, change, migration

**Stopped**:
A session whose container is gone but whose history, worktree and events are kept, and which can be resumed. Reached from `idle` by `evict`, `idle_stop`, `drain` and `disk_quota`, from a killed `running` turn by the abort ladder, and from any live state by a **clean exit** — the container's own exit code `0` with no **expected stop** recorded, which is the agent finishing rather than failing; never a dead end, because resume always accepts it. A delete can leave one on its way past: a running turn it had to stop (reason `deleted`) and then would not remove, which is a `stopped` session with nothing wrong with it.
_Avoid_: Ended, closed, paused, evicted

**Expected stop**:
The row's record that a stop of this session's container was the server's own: `sessions.expected_stop`, written by the one stop routine before every `docker stop -t 10` and cleared by a new container's provisioning (and by the exit classification that consumes it). It is what tells an eviction or an idle stop apart from a crash, and it is deliberately **not** part of the session object the API answers. Its machine name is `Stopper`, the one place the flag and the stop live together.
_Avoid_: Planned stop, graceful stop, stop flag, stopping flag

**Exit classification**:
The decision spec item 6 makes about a container that stopped: with the **expected stop** recorded it was our stop, so the session stays `stopped`; without it, exit code `0` is the agent finishing (`stopped`, reason `pi_exit`) and anything else is a failure (`error`, reason = the last five lines of stderr, which the badge shows as its last line). It is a pure function (`exit::classify`) plus the one entry point that applies its answer (`Exits::record`), which also appends what the container printed to the **session log**. `unexpected_exit` is the failure arm's trigger, `pi_exit` the clean one's. Its observer is the attached stdio: a detached `--rm` container leaves nothing to inspect.
_Avoid_: Exit code, exit status, death, crash detection

**Resume**:
Bringing a stopped (or failed) session back under the same id: the transition table's `resume` row takes it to
`starting`, and provisioning walks it to `idle`. It is the operator's action on a `stopped` or `error` session and a
**row action** on the **sessions screen** — `resumeOffered` is the rule that draws the button in those two states and no
other — because it is a request about a session whose container is gone rather than a keystroke (ADR-0143). The same
button is in the **Box** a **session screen** draws when the session has no terminal, and the two buttons make one request
(`main.ts`'s `postResume`): a screen that says "a resume provisions it again" is where the operator acts on it
(ADR-0145).
_Avoid_: Restart, reopen, revive, unpause, wake

**Live session**:
A session in `starting`, `idle` or `running` — the only states the cap counts. `stopped`, `error` and `deleting` are not live, so a machine may hold any number of them.
_Avoid_: Active session, running session, open session

**Cap**:
`max_live_sessions`: how many live sessions a machine allows at once, and never fewer than one. A create at the cap stops the least recently active `idle` session and takes its slot, and answers 409 `cap_reached` only when nothing is idle to stop; a resume at the cap refuses (ADR-0022).
_Avoid_: Limit, quota, maximum sessions

**Disk floor**:
`min_free_gb` (default 20, and `0` means **no floor**, ADR-0068): the free space the data root's filesystem must
have before a machine starts work. One measurement — `df -Pk`, its `Available` column in `disk::available_gb`,
the comparison in `disk::verdict` — is read by three places: `serve`'s **preflight**, which refuses the boot;
`doctor --quick`, which prints the same finding; and the two request paths that *start* work,
`POST /api/sessions` and `POST /api/sessions/{id}/resume`, which answer `507 disk_floor` below it with a
sentence naming both numbers and the fix. Only a run that provisions containers is measured at all
(`disk::guarded`: Docker, and not a `hub`) — so on a stub run `doctor` still reports the `disk` line and the
request paths do not ask, which is the same split as a stub `serve` booting on a full disk — and `0` means
*nothing is measured*, not "measured and passed", so a floor of `0` needs no `df`. The refusal is asked before
the project's refusals and before the cap, and only starts are refused: nothing on a running turn's path reads
the disk. Its machine names are `disk::{measure, available_gb, verdict, guarded}`, `http::disk::refusal`,
`DISK_FLOOR` and `ApiError::disk_floor`.
_Avoid_: Disk quota, storage limit, free-space check (a **disk floor** is the machine's; a **session disk cap**
is one session's)

**Session disk cap**:
`session_disk_soft_gb` (default 20, and `0` means **off**): how large one session's worktree may grow before
the machine stops it, so one bad build cannot starve the others. A **watchdog** (`quota::Quota`, spawned by
`serve` beside the **sweeper**) measures every `running` and `idle` session's worktree with `du -sk` on a
five-minute tick — the interval is a constant, because it *is* the policy — and when the size is over the cap
it ends the turn (the **abort ladder**'s second rung, with the reason `disk_quota`), moves the row to
`stopped` (never `error`), stops the container through the **expected stop**, and writes one `error` event with
`code: "disk_quota"`, the measured size and the cap. The stop is **resumable after cleanup**: nothing is
deleted, and the operator raises the cap for a large Rust project rather than fighting it, because `target/`
and `node_modules/` are inside the worktree and therefore counted. Caches are per session (decision D2, spec
item 14): nothing a session mounts is shared except the project's `.git`, so a first build is slow and nothing
else pays. **Amended by ADR-0107:** one Rust session's full test run and both musl release builds measured 9.6 GB
of `target/`, so the shipped default is 20 — and a cap that exempted a build tree would not be the watchdog it
exists to be.
Its machine names are `quota::{Quota, DISK_QUOTA, watchable, measure, over}`, the trigger
`Trigger::DiskQuota`, the event kind `events::ERROR` and the reason `DISK_QUOTA`.
_Avoid_: Disk quota (the code's word, not the concept), storage limit, per-session filesystem, hard cap

**Evict**:
Stopping the least recently active `idle` session so a create can take its slot: the row becomes `stopped` with reason `evicted` and the container is stopped, while history, worktree and events stay. "Least recently active" is `last_active_at`, and a `starting` or `running` session is never a candidate — it is live and its turn is nobody's to end. Its machine names are `Trigger::Evict`, `SessionRepository::oldest_idle` and the reason `EVICTED`.
_Avoid_: Kill, delete, prune

**Idle stop**:
Stopping an `idle` session whose terminal has been **quiet** for `idle_stop_min`, so a machine the operator
forgot about is not a bill. Quiet is the session's **Recording**: the newest chunk it holds is older
than the bound, or it holds none — and the row's `last_active_at` is the query's half of that, never the
whole rule. A session with an attached **Pane** is never swept, because a silent agent that is
thinking hard looks exactly like an abandoned one and the only fact that separates them is somebody reading
(ADR-0141). The row becomes `stopped` with reason `idle_stop`, `stopped_at` moves with it, and the slot is
free at once; the container is stopped after the row, and history, worktree and events stay, so a resume
continues the session. Only `idle` is a candidate — a `starting` or `running` session is working, and `error`
and `deleting` belong to flows of their own — and `0` is the key's off switch. Its machine names are
`Sweeper`, `sweeper::quiet`, `Trigger::IdleStop` and the reason `IDLE_STOP`.
_Avoid_: Reap, timeout, expiry

**Sweeper**:
The background task that applies the **idle stop**: on a fixed tick it reads every session whose
`last_active_at` is older than `idle_stop_min`, asks whether its **Recording** has a chunk inside the
bound and whether a **Pane** is attached, and moves each one that has neither to `stopped` with
reason `idle_stop`, handing the container's `stop` to a task of its own. It is a policy rather than an
endpoint — nothing a client sends starts it — and a process has one, spawned by `serve` unless the key is
`0`. Its machine names are `Sweeper`, `Sweeper::sweep` (one pass, which a test awaits) and `sweeper::quiet`.
_Avoid_: Reaper, janitor, cron, garbage collector

**Startup reconcile**:
The pass `serve` makes before the listener answers anything, putting right what a `kill -9` left behind: every
row that was live when the process died (`starting`, `idle`, `running`) is moved to `starting` through the
table's `crash_recovery` row and provisioned again — a row whose turn was in flight carries the reason
**`interrupted`**, so it comes back `idle · interrupted` — and every name no row owns is removed (a leftover
container unless its row is a delete in progress, an `agents_*` network and a `.worktrees/<id>` directory only
when no row has the id). It never deletes a branch or a ref, and it never finishes a `deleting` row's teardown.
A second pass leaves the same names and the same rows; it restarts the live sessions again, which is what a
reconcile is. Its machine names are `Reconciler`, `Reconciler::run`, the reason `INTERRUPTED` and the trigger
`Trigger::CrashRecovery`.
_Avoid_: Recovery job, crash handler, cleanup, janitor

**Stopped-session expiry**:
The daily policy that removes a session nobody came back to, so the operator does not prune by hand: a row
`stopped` for longer than `stopped_ttl_days` (default 7) is handed to the **Delete flow**, which snapshots it
first and keeps its **Kept work** — which is why an expiry is a delete and never a purge. A **WIP snapshot** that
fails skips the row instead of forcing it (a policy may not discard work), and nothing about the row moves, so
the same row is a candidate tomorrow: the retry is the candidate set. An `error` row is never a candidate, and
neither is one already `deleting`. It is item 15's `stopped_at` clock that decides, and the **Sessions screen**
shows the days a stopped row has left from that column plus the machine's window. Its machine names are
`expiry::Expiry` (and `Expiry::sweep`, one pass a test awaits), `expiry::TICK`, `expiry::cutoff`,
`Trigger::Expire`, `SessionRepository::expired_before` and `sessions::complete_deletion` (the **Delete flow**'s
second half, which the operator's `DELETE` runs too).
_Avoid_: Prune, reap, garbage collection, cron, auto-cleanup

**Delete flow**:
The one way a session is removed, and the only thing here that destroys work. `DELETE
/api/sessions/:id` ends a running turn first, takes a **WIP snapshot**, moves the row to `deleting` and
answers 202; a background task then revokes the session's key, removes what the backend owns, and
removes the row and its event log. A snapshot that fails answers 409 **unsaved work** unless the
request carried `?force=true`, and the session is left where the delete found it — except that a
running turn has already been ended by then, which is the order the spec asks for and the price of
learning that the work could not be saved. Repeating the request while the row exists re-runs the
removal; once the row is gone the answer is 404. It has two **halves and two callers**: the request half
(`sessions::deletion`) reads the row, answers a `deleting` one by re-running the removal and ends a running
turn, and the second half (`sessions::complete_deletion`) is the snapshot, the keep rules, the transition and
the spawned task. A `DELETE` is not its only entry — a **Merge** with
`delete_session` runs the same request half with `force` false and the target it just landed in, so the branch
is not **Kept work**, and a **Stopped-session expiry** runs the same second half with `Trigger::Expire` and
`force` false, which is what "using the delete flow" means.
Its machine names are `Deleter` (and the task's `Deleter::remove`), `Trigger::Delete` and the state `deleting`.
_Avoid_: Purge, drop, cleanup, destruction

**Kept work**:
What a **Delete flow** leaves in the project repository, because deleting a session must not mean losing
its work: branch `agent/<id>` when its **Ahead** is greater than zero and it is not merged into a **Target
branch**, and `refs/holosmith/wip/<id>` when its tree differs from the branch's. The delete's answer names
them (`kept`), and recovery is `git branch rescue refs/holosmith/wip/<id>`. A repository that cannot answer
keeps the branch — "cannot tell" is never "delete" — and claims nothing. One request adds a fact: a **Merge**
whose `delete_session` is true passes the commit it measured (`landed`), and a branch whose tip **is** that
commit is not kept, because the work is in the target whatever `git merge-base --is-ancestor` says about a
`squash`. A branch that has moved since is the ordinary question's, so a commit the merge never saw is never
deleted. Its machine names are `worktree::Retained`, `Worktree::retained` and the `landed` parameter that
travels from `sessions::deletion` through `Backends::retained`.
_Avoid_: Preserved work, residue, leftovers, orphan branch

**Unsaved work**:
A session's uncommitted changes that no **WIP snapshot** could record, which is what makes a delete
answer 409 `unsaved_work` instead of removing the session. `?force=true` is the operator saying the
work may go anyway; it forgives the failure, it does not skip the attempt.
_Avoid_: Dirty worktree, lost changes, uncommitted state

**Drain**:
Refusing new work and waiting for running turns to finish, so the machine can restart. `holosmith drain [--wait 10m]`
asks for one over the **admin socket** and is answered with one word — `drained`, `expired` or `refused` — which is
the exit code (0 only for `drained`). It is the process's, not the database's: `draining` is a bit the restart
clears, so there is nothing to un-drain. Its wait is the `running` rows, its stop is every `idle` row with reason
`server_restart` through **expected stop**, and it is **not** a shutdown — `serve` keeps answering reads, and
`SIGTERM` is still what ends the process.
_Avoid_: Shutdown, quiesce, pause

**Provisioner**:
The background work that turns an accepted session into a running one, reporting progress by step.
_Avoid_: Launcher, bootstrapper

**Step**:
One of the four parts of provisioning, in order: `worktree`, `network`, `container`, `pi`. Its
machine name is the `Step` type, and its word is what a `session.status` event carries in `step`. A
step event reports that the step is now running. The event that ends a *successful* provisioning
carries `null`, because no step is running then; the event that ends a failed one names the step
that failed.
_Avoid_: Phase, stage, task, milestone

**Backend**:
What performs provisioning and the session lifecycle: the stub backend, or the Docker backend. Its
machine name is the `SessionBackend` trait; `runtime::Backend` is only which backend this run chose
and is not a backend itself.
_Avoid_: Provider, driver, engine, runtime

**Stub backend**:
A session backend that produces sessions, turns and events without Docker, git or a real agent.
_Avoid_: Mock, test mode, dry run

**Fake pi**:
`holosmith container fake-pi`, and the `/usr/local/bin/pi` a **smoke image** puts in front of it: one program with two
behaviours, and the flag says which. With `fake_pi::TERMINAL_FLAG` it is a program on a terminal — it draws
`fake_pi::TERMINAL_LINE` with a real screen sequence and exits 0 — which is what a **smoke run**'s session needs now
that its container runs the helper with pi on the pty it owns. Without the flag it is the JSONL peer: it speaks pi's
side of the RPC protocol, answering every command with a `response` carrying the id it was *sent* and printing the
**recorded turn** after the `prompt`'s answer, which is what the mapping's own tests and the gate's first smoke arm
drive. Either way it is reached through pi's own name (a two-line wrapper), so the launch line, the terminal and
`agent::version_check` are the shipped ones, and `fake-pi --version` answers the **pinned pi version** rather than the
check being skipped. Its machine names are `fake_pi::draw_on_terminal`, `fake_pi::replay`, `fake_pi::Header` and
`fake_pi::records`. It is not the **stub backend**: the stub is in-process and provisions nothing (ADR-0001), while
this is a process inside a container that the backend really launches.
_Avoid_: Mock pi, stub pi, test agent, fake backend

**Agent process**:
The one process a session's container runs: `holosmith pty --protocol 1 -- pi …`, the **pty** helper with pi on the
terminal it owns (ADR-0136, ADR-0137). Its stdout is the terminal's bytes — pi's output and pi's stderr in one stream,
because both point at the pty's slave — its stdin takes frames, and the exit code is pi's own, so it is what the **exit
classifier** reads. One process per launch; a resume starts a new one, and the **launch generation** is what tells an
old process's exit from the current one's. "Ready" is its **first bytes**, not a handshake: it has no command to send.
Its machine names are `agent::Agent`, `Agent::first_bytes` and `ProcessEnd`.
_Avoid_: Container (the container is what runs it, and a stopped session has neither), worker, child

**Agent directory**:
`<data>/sessions/<id>/pi-home`: the directory the agent process reads its configuration from, as
`PI_CODING_AGENT_DIR` names it. It is a **mount** of the session's container, at its own host path, and it
is seeded once from a template with the session's model and thinking level and no secrets.
_Avoid_: Pi home, config dir, profile

**Box**:
The rectangle a **session screen** draws for a session's terminal, `div.terminal-pane`: the head a state's sentence and
its action are drawn in (`.box-head`), and the screen the emulator draws in (`.box-screen`) under it (ADR-0145). A box
with no screen is the height of what it says, which is how `starting`, `deleting` and a session this machine has no pane
for are drawn. It is not the glossary's **Pane**, which is one browser's connection to a session's terminal: the box is
the rectangle on the screen that shows what that connection draws, or says why there is none. Its browser names are
`main.ts`'s `drawBox`, which fills it from the state's rule, and `showScreen`, which is its one writer for whether it has
a screen and whether the **terminal keys** are under it.
_Avoid_: Panel, frame, viewport

**Pane**:
One browser's connection to a session's **terminal**: the WebSocket at `GET /api/sessions/{id}/terminal`, and one
connection per tab that shows a screen (ADR-0138). Bytes down are what the terminal receives, bytes up are what it
drew, and the two directions share the connection's one lifetime because a keystroke written into a pty that has gone
is a keystroke lost with no error. A pane **attaches and never spawns**: a session has exactly one pty, made by the
launch inside its container. Closing a pane writes nothing — not the row's `last_active_at`, not its `status`, not an
event — so what survives a reload is the session, its container, its pty and the agent's work in it, and a reloaded
pane is a new connection to the same terminal whose screen it is sent from its first byte: the connection opens on the
**replay** of the session's **recording** (ADR-0140), and a terminal that has already ended is replayed in full and
then closed. That is scoped by the launch: a pane is answered while this process holds one, so a session a restart
forgot — an `error` row, which the reconcile leaves alone — keeps its recording and answers `409 no_terminal` until a
resume gives it a terminal again. A pane also reports the **grid** it is showing the terminal in, as its one text
message, and the smallest attached pane's grid is what every pane writes (ADR-0139). Its machine names are
`agent::Terminal`, `agent::Output`, `http::MAX_MESSAGE`, `http::terminal::replay` and `AppState::panes`; its browser half
is `web/src/terminal.ts`, which is the app's only import of its emulator (ADR-0142).
_Avoid_: Window, view, tab, session (a pane is one connection to a session, and many panes may share one), socket (the
word
for the transport, not for the thing an operator opens)

**Terminal channel**:
The WebSocket a **pane** is: the one channel a session's terminal's two directions travel on, and the reason the event
stream plus a `POST` could not be it (ADR-0138). It carries the terminal's bytes as binary messages, and a **text**
message is the channel's one control frame: the pane's **grid** as `{"cols": …, "rows": …}` (ADR-0139). A text
message that is not that object is refused with one sentence and a close, because a frame must not be guessed out of a
stream of keystrokes. Its handshake is checked once, by Origin, because a WebSocket is not protected by CORS and a
browser cannot put the client header on one; the bytes after it are not re-checked. Its inbound bound is one name, and
a pane that falls behind the terminal's bounded fan-out is closed with a reason naming the loss rather than given a gap.
_Avoid_: Terminal stream (that is the **stream**'s word, and it is SSE), pty channel, socket protocol

**Grid**:
How many columns and rows a **terminal** draws for, which is what the pty's `TIOCSWINSZ` is set to and what pi lays its
screen out in. The session's grid is the **smallest attached pane's**, taken as the per-dimension minimum over the panes
that have reported, so one client is unconstrained and two are both letterboxed to what they can share (ADR-0135 D3,
ADR-0139). It reaches the pty as a tag-2 frame the helper applies, and a frame naming the grid the master already has
is dropped. A report of zero — a backgrounded browser — is not a size and is ignored rather than applied or closed. Its
machine names are `agent::Grid`, `agent::Terminal::resize`, `pty::TAG_RESIZE` and `StreamRegistry`'s `report`/`grids`.
_Avoid_: Size (the word for a file's or a response's bytes, not a screen's), dimensions, geometry, viewport, resize
(the verb, not the thing)

**Recording**:
A session's terminal output, kept durably: one row per **chunk**, written by the reader of the helper's stdout (and by
the stub's stand-in) rather than by a **pane**, and kept until the session is deleted (ADR-0140). Its seq is the
session's own `last_chunk_seq` counter — a second counter and not the **event** log's `last_seq`, because a terminal's
bytes and a session's events are two streams with two readers — bumped inside the insert's transaction, so it is
strictly increasing with legal gaps and never derived from `MAX(seq)`. It is not bounded by `session_disk_soft_gb`:
that watchdog measures the session's worktree, so the recording's growth is visible to the data root's size and to the
machine's free-space floor and to nothing else. Its machine names are `recording::Recording`,
`crates/holosmith/migrations/0009_terminal_chunks.sql` and `sessions.last_chunk_seq`.
_Avoid_: Transcript (retired, and it was the **event** log's), scrollback, history, buffer, output log, screen (a screen
is what an emulator makes of the bytes)

**Chunk**:
One row of a session's **recording**: the bytes a terminal drew between two reads, with the seq that row carries. Chunks
are never merged — a chunk of terminal bytes is already an arbitrary length, so folding two buys nothing — which is why
a **replay** hands an emulator exactly the pieces the terminal produced, in order. Its machine name is
`recording::Chunk`, and one piece on the pane's fan-out is `agent::Output::Bytes { seq, bytes }`.
_Avoid_: Frame (that is the pty helper's), delta, line, message, block

**Replay**:
What a **pane** is sent when it attaches: the session's whole **recording**, in seq order, in keyset pages, and then
the live stream — so a reload, a phone that slept, or an operator who comes back tomorrow sees the screen rather than a
blank one (ADR-0140). It is a replay and not a snapshot: the bytes are streamed and the client's emulator is what turns
them into a screen, which is why the cost of opening a session is everything the session ever printed. A pane that
lags *while* replaying resumes from the last row it sent, because the rows are all in the table; a pane that lags after
the record is whole is closed and reconnects. Its machine names are `http::terminal::replay` and
`http::terminal::REPLAY_ROWS`/`REPLAY_BYTES`.
_Avoid_: Snapshot (that word is the **message snapshot**'s, and it is the opposite idea), restore, resync, catch-up

**First bytes**:
What "ready" means now: the first bytes off the terminal's helper, which is the fact that pi started and is
what makes a `starting` session `idle` (ADR-0137). It replaced the **ready handshake** — a `get_state`
command and the `response` that repeated its `id` — when `--mode rpc` went. Not a delay: a process that
never draws fails the **step** that asked, under the same thirty-second bound.
_Avoid_: Health check, warmup, ping, handshake

**Launch generation**:
The number that says which launch of a session's container is current. Every launch bumps it, the backend's
registry holds it beside the **agent process**, and an exit whose generation is no longer the current one is
not news: nothing is recorded, because a newer container has replaced the one that ended. Its machine name is
`Launched::generation`, and what it answers is `ProcessEnd::NotCurrent`.
_Avoid_: Incarnation, attempt, epoch, version

**Launch line**:
### Events and history

**Event**:
One durable record in a session's stream, identified by a strictly increasing seq. Stored in the `events` table and written only by the event writer.
_Avoid_: Log line, message, item

**Seq**:
The per-session sequence number of an event, assigned by the event writer from the session's `last_seq` counter and never reused — except by a **message snapshot**, which takes the highest seq of the delta rows it removed, so gaps are legal exactly where compaction removed rows.
_Avoid_: Offset, id, index

**Session log**:
`<data>/sessions/<id>/session.log`: the append-only file that holds the server's own **launch line** and then what the
container's process printed — the terminal's bytes, kept as a bounded tail (`agent::TERMINAL_TAIL`, drained from the
pipe but not stored whole) with escape sequences and redraws and all, because that is the stream — followed by
`docker run`'s own stderr (`agent::ERRORS_TAIL`): the CLI's sentences and the helper's refusals, which is all a launch
that never reached the container has to say. No timestamps. It is the complete record, where the row's `status_reason`
keeps only `exit::REASON_LINES` of what the terminal *showed* of a failure. Its machine names are `exit::LOG_FILE` and
`exit::session_dir`. The badge a row shows is not this file: a multi-line reason is rendered as its last line, clipped,
by `transcript.ts`'s `stateText`. `holosmith logs --session ID` is its reader (and `-f` follows it), which is why the
command needs no `tail`.
_Avoid_: Container log, pi log, stderr log, transcript

**Event writer**:
The one thread that assigns each event's seq, commits a batch of events in one transaction, and only then broadcasts it. Its two handles are `EventWriter` (a producer appends) and `EventStream` (a subscriber reads committed events).
_Avoid_: Logger, event loop, queue

**Stream**:
The HTTP response at `GET /api/sessions/:id/events`: one session's committed events as server-sent events, replayed from the client's last-seen seq and then delivered live. Its SSE `id` field is the seq. Not the `EventStream` handle, which is the in-process subscriber the event writer broadcasts to.
_Avoid_: Event stream, connection, feed, socket

**Last-Event-ID**:
The request header a reconnecting client sends: the last SSE `id` it received, which is a seq. The replay starts at that seq plus one; absent or unusable, it starts at the newest `history_window` messages — a **Truncated history** — or at the beginning when the log fits the window.
_Avoid_: Cursor, offset, resume token, since

**Stream registry**:
The per-session record of open streams that `AppState` carries: how many are open, one close signal each, and — for a
session's **panes** — the **grid** each has reported, whose per-dimension minimum is the session's. Its machine names
are `events::StreamRegistry` and `events::StreamGuard`, with `count`, `report` and `grids` as the reads.
_Avoid_: Subscriber list, presence, connection pool

**Keep-alive comment**:
The `:` line axum's keep-alive writes on a stream that has been silent for 15 s, so an intermediary cannot idle-close it. Its machine name is `KEEP_ALIVE_INTERVAL`, re-exported from `http`; nothing writes it by hand.
_Avoid_: Heartbeat, ping, keepalive event

**Delta**:
An incremental piece of model output that is appended to a message.
_Avoid_: Chunk, token, fragment

**Turn error**:
One event saying something a turn could not do: `{"reason", "method"}`, and the transcript's fifth kind.
It has **no message id** — one frame, one block, nothing continues it, exactly a **turn steer** frame's
shape — and its one producer today is an extension's dialog, which a session cannot answer and therefore
cancels: the `reason` is the sentence the screen shows and the `method` is pi's own name for what was
asked. Its machine name is `turn.error` (`TURN_ERROR`) and `rpc::Cancel::frame`.
_Avoid_: Error event, failure, warning, exception

**Coalescing**:
Merging the consecutive deltas of one message and kind inside one event-writer commit into a single row with one seq, so a streaming turn does not make the log grow one row per token: `events::coalesce`, applied to the writer's batch before it becomes rows. The merged row keeps the first event's `created_at`, and the transcript cannot tell it from the deltas it replaced.
_Avoid_: Batching, debounce, dedupe, aggregation

**Tool call**:
One call the agent makes to a tool inside a turn, reported as two events: `tool.start`, which carries the
tool's name and its arguments, and `tool.end`, which carries its output. A call is keyed by its
`tool_id` and is its own block in the transcript, never a message block.
_Avoid_: Tool use, function call, invocation, action

**Usage**:
The token counts a message ends with: `in`, the tokens the message consumed, and `out`, the tokens it
produced. They arrive on `message.end` as `{"usage": {"in": …, "out": …}}`, and the screen shows them as
one `in N · out N` line inside the message's block. They are added to the session's **spend** by the event
writer, inside the transaction that assigns the event its seq, and a `message.end` that carries none is a
message whose cost is unknown — never a free one. Drawing the totals on the session screen is that story's.
_Avoid_: Cost, tokens, billing, price

**Spend**:
What a session has cost so far: its two `usage` columns summed, `usage_in + usage_out`, which is the one
number the **token budget** compares with its ceiling. It accumulates over the session's life — every
`message.end` adds its own counts — and a resume does not reset it, because the spec's ceiling is per
session and a resumed session is the same work. Its machine name is `SessionRepository::spend`, and the add
is `SessionRepository::add_usage`, whose one caller is the event writer's batch.
_Avoid_: Total cost, running total, counter, budget used

**Token budget**:
The ceiling `max_session_tokens` puts on a session's **spend**, so one runaway loop cannot drain the quota.
At or over it — reached, not overshot — the turn runner ends the turn through the shared ladder with reason
`budget_exceeded`, from a task of its own; a turn that settles between two polls instead records the reason
on its own ending, and the next turn trips on its first poll. Unset is unlimited, and it is the one key in
item 13's table whose absence is the off switch, where the timers use `0` instead. A backend that reports no
**usage** leaves the budget with nothing to count, so what it counts is what was *reported*, and the
session screen says so in a sentence rather than showing a zero. Its machine names are
`max_session_tokens`, `Turn::over_budget` and the reason `BUDGET_EXCEEDED`.
_Avoid_: Limit, quota, cap (the cap is `max_live_sessions`), ceiling

**Delta kind**:
Which of a message's two kinds of output a delta belongs to: `text`, the answer, or `thinking`, the agent's reasoning, which the screen renders apart from it. Its machine name is `kind` in a `message.delta` payload; it is not an event kind, because one message holds both kinds. On screen, each kind has its own node inside the message's block, and that node is never called anything else.
_Avoid_: Channel, stream, type, part

**Message id**:
The identifier a delta and a snapshot name, and the key a transcript holds one block under. Minted by the producer, unique within a session; its machine name is `message_id` in the payload. pi's messages carry no id, so the **mapping** mints one per assistant message: `msg-<the process's start instant>-<a process-wide counter>`, the stub's shape for the stub's reason — a restarted process that began again at `msg-1` would fold a new turn's deltas into a previous turn's block against a durable log.
_Avoid_: Message key, uuid, index

**Record** (retired): The word was pi's RPC unit: one JSON object printed on its stdout in RPC mode, framed by a lone LF (`docs/rpc.md`) — a `response` to a command, a session event, an extension UI request, or the process's own bookkeeping — which was at most one frame and never an **event** itself. It retired with the channel that carried it (ADR-0137): the container's main process is the **pty** helper and its stdout is the terminal's bytes, so the reader that split records (`agent::read_records`) and the value a turn was handed (`agent::Received`) are gone, and nothing in this build produces a record any more. The word survives only in the committed *recordings* — the five fixtures `tests/rpc.rs` replays through the **mapping** — and in the fake's JSONL behaviour.
_Avoid_: Line, message, frame, event

**Mapping**:
The one translation from a retired **record** to a **frame** (an event's kind and payload): `src/rpc.rs`'s `Mapping::map`, one record in and at most one frame out, plus the two facts a turn's stream needed (which message id is being streamed, how many records it declined). Pure — no clock, no database, no agent — so a fixture recorded from a real turn replays through it. **Nothing calls it**: a session's agent is a terminal and there are no records to map, so `rpc::pump` — the loop that appended what the mapping produced — is gone (ADR-0137), and this code is kept with its five fixtures because it is the measured record of what the frames *were*. A record it has no frame for is counted and dropped, never fatal.
_Avoid_: Adapter, translator, decoder, serializer

**Message snapshot**:
One event that replaces the deltas of an old message with its whole state: `{"message_id", "text", "thinking"}`. It is the transcript's only replacing frame — a client applies it by message id, so receiving one after partial deltas is safe — and it takes the highest seq among the delta rows it replaces, which is the one place a seq is reused. Its machine name is `MESSAGE_SNAPSHOT` and its event kind is `message.snapshot`.
_Avoid_: Compaction record, rollup, summary

**Compaction**:
Replacing the delta rows of messages completed more than a day ago with one **message snapshot** each. A message is eligible when it has a `message.end` older than the 24-hour window — the spec's number, and deliberately not a config key — still has delta rows and has no snapshot yet; the fold is per session and inside one transaction, it never runs for a session whose turn is running, and `message.end`, tool frames and turn boundaries are never removed. Its machine names are `compactor::Compactor` (with `sweep` and `fold`) and `EventRepository::compact`.
_Avoid_: Cleanup, pruning, archiving, summarising

**Message**:
A completed unit of conversation output (text plus thinking) that deltas accumulate into.
_Avoid_: Bubble, response

**Transcript**:
The session screen's ordered output: one block per message id, with a marker per turn boundary. Its machine name is the `Transcript` model in `web/src/transcript.ts`, which folds stream frames into the changes the page applies and is tested without a DOM.
_Avoid_: Log view, output, console, chat

**History**:
The events of a session that a client can read back, in pages.
_Avoid_: Log, archive, transcript

**Truncated history**:
A replay that does not reach the beginning of the log: the stream sends the newest `history_window` messages and announces where it started with a `history.truncated` frame carrying `before_seq` and `turns_before`. The frames below that cursor are what `GET /api/sessions/:id/events/history?before=` answers, one page per "Load earlier" click. It is a property of one replay, never of the log — the rows are all still there.
_Avoid_: Partial log, clipped history, head cut

### Work and results

**Worktree**:
The git worktree that holds a session's files, on its own branch: `<projects>/.worktrees/<id>`, on branch `agent/<id>`, made from the project repository's `HEAD`. Its machine name is `Worktree` in `crates/holosmith/src/worktree.rs`, which is also where the creating, counting and removing live.
_Avoid_: Checkout, copy, clone

**Start lock**:
The per-session mutex a container start holds, so two starts of one session cannot interleave `rm -f` with `run` and make one of them fail with "the name is already in use". It is `DockerBackend`'s, and it is `tokio`'s because it is held across an `await`.
_Avoid_: Create lock, session mutex, start guard

**Session container**:
The container one session runs in: the name `s_<id>`, the image its project resolves to (a **project image**, or `base_image` when the project carries no recipe), and the mounts the session needs. Its machine name is `SessionContainer` in `crates/holosmith/src/container.rs`.
_Avoid_: Agent container, sandbox, box (not for a container: the rectangle on a session's screen is the **Box**)

**Session shape**:
The lifecycle, hardening, limits and identity a container has because it is a session's: `-i --rm --init`, `--cap-drop ALL` with `--security-opt no-new-privileges` and `--workdir /work`, the three `container_*` limits, and `--user` as the data root's owner. Its machine name is `SessionShape` in `crates/holosmith/src/container.rs`, consumed by `SessionContainer::run_args` and by `ImageRun::run_args`, so a second spelling of one of those flags is a second place to forget it.
_Avoid_: Flags, options, container settings (that is `ContainerSettings`)

**Mounts**:
The four bind mounts of spec item 1 that make a session's files reachable: the worktree at `/work` (writable), the project repository's `.git` at its own host path (writable, because `objects`, `refs`, `logs` and `worktrees/<id>` are what a commit writes), and `.git/hooks` and `.git/config` stacked on top of it **read-only**, because each is a way a repository could run a program on the host. Each keeps its host path inside the container except `/work`, because a worktree's `.git` file holds an absolute `gitdir:`. Its machine name is `Mounts` in `crates/holosmith/src/container.rs`.
_Avoid_: Volumes, binds, mounts list

**Refused project**:
A project the machine will not start a session for, answered by the create (and by a resume) with one sentence and one of four codes: `git_not_directory` (a `.git` that is not a directory, or no checkout at all), `submodules_present` (`.gitmodules` or `.git/modules`), `worktree_config_enabled` (`extensions.worktreeConfig`), and `unusable_image` (a `docker/Dockerfile` that is not a regular file, is empty, cannot be read, or a project name Docker cannot spell as a repository — the sentence names the path). Its machine name is `Refusal`, answered by `worktree::refuse` and by `projectimage::resolve` for the image, asked through `Backends::refuse`; nothing is written for it, and a stub run refuses nothing because it mounts no repository. A project with **no** recipe is not refused: it runs `base_image`.
_Avoid_: Invalid project, bad repo, unsafe project

**Session branch**:
The branch `agent/<id>` that a session commits to, in the project repository.
_Avoid_: Agent branch, feature branch

**Base commit**:
The commit a session branch started from. "Ahead" is measured from here.
_Avoid_: Parent, origin, fork point

**Ahead**:
The number of commits a session branch has that its base commit does not: `git rev-list --count <base_commit>..agent/<id>`. It is computed when it is asked for, and never stored.
_Avoid_: Distance, progress, delta

**Behind**:
The number of commits a **target branch** has that a session branch does not: `git rev-list --count agent/<id>..<target>`. The other half of **Ahead**, and computed rather than stored. It is `null` (not `0`) when the repository has no target, because there is then no branch to be behind.
_Avoid_: Lag, drift, gap

**Target branch**:
The branch a session's work is merged into: the first **existing** branch of the configured `[merge] targets`, in that order (default `main`, then `master`), which is the one the UI preselects. A name the repository does not have is not a target — for the read *and* for the merge (`422 bad_target`), which are one rule rather than two. A **Merge** may write only a branch in that list, and where it writes it depends on which checkout holds it (see **Fast-forward**).
_Avoid_: Main, trunk, destination

**WIP snapshot**:
A commit of a session's uncommitted work at `refs/holosmith/wip/<id>`, stored by a **temporary index**
(`GIT_INDEX_FILE`) so the branch, the working tree and the session's own index are never touched. The
identity is `holosmith <holosmith@localhost>`; a tree equal to `HEAD` removes the ref instead of writing a
commit that says nothing. It runs on every `agent_settled` (`Turn::finished`), before every stop
(`Stopper::stop`) and before a delete. Its machine names are `snapshot::take` and
`holosmith container snapshot`.
_Avoid_: Stash, backup, autosave, checkpoint

**Commit author**:
The `user.name`/`user.email` pair git stamps on a commit, and the one value this build gives a session: `holosmith <holosmith@localhost>`, the same constant a **WIP snapshot** and a **Merge** carry. It reaches the **Session container** as `<data>/sessions/<id>/pi-home/gitconfig`, written on every start and named by `GIT_CONFIG_GLOBAL` — two non-secret strings that appear in `git log` anyway, which is why this is not the credential the mount and environment rules forbid. Every commit in a session carries it, so the history is coherent but says nothing about who drove it. Its machine names are `container::{git_config, GIT_CONFIG_FILE, GIT_CONFIG_ENV}` and `DockerBackend`'s `write_git_config`.
_Avoid_: Identity (that is the **Machine**'s, and an unreadable one is a refusal), committer, signature (that is `commit.gpgsign`)

**Project backup**:
One git bundle of a project repository — every branch and tag, `--all` — taken at most once per calendar day (UTC) when `project_backup` is on: `<data>/backups/<project>-<YYYY-MM-DD>.bundle`. It is written aside, verified with `git bundle verify`, then renamed into place, and the last seven days per project are kept; the create takes it before the session can touch the repository, and a failure is a log line that does not block the session. Its machine names are `backup::Backups` and `Backups::take`.
_Avoid_: Snapshot (that is the message snapshot and the WIP snapshot), archive, dump, checkpoint

**DB backup**:
Retired. A promotion used to take `VACUUM INTO backups/app-<ts>.db` before the switch and keep five
(`backup::Snapshots`, ADR-0082 D9); no mode of `scripts/deploy.sh` takes a copy and nothing replaces it, so a machine's
database has no scheduled recovery point (ADR-0134). Take one by hand — `sqlite3 <data root>/app.db "VACUUM INTO
'<somewhere>/app.db'"` — on a stopped or drained machine.
_Avoid_: Snapshot (that is the message snapshot and the WIP snapshot)

**Tool image**:
One image a tool's result carried, stored as its own file beside the call's text:
`<data>/sessions/<id>/tool/<tool_id>-<block index>.<ext>`. It is named by `tool.end`'s `images` entries
(`index`, `mime`, `output_ref`) and read through `GET /api/sessions/{id}/tool-image/{tool_id}/{index}`,
which serves the bytes with the type the *file* has. The bytes are never in an event payload, for the
reason a **tool call**'s output is a file, and the `index` is the block's position in pi's
`result.content`. The text of the same result keeps `[image]`, so a result with no store still says one
was there, and the transcript draws **one link per picture** rather than the picture itself.
_Avoid_: Attachment, picture, screenshot, image blob

**Changes view**:
The answer to `GET /api/sessions/{id}/changes`: what a session's branch changed against its **base commit** and whether it would merge into its **target branch**. Eleven keys — `branch`, `base_commit`, `head`, `target`, `ahead`, `behind`, `dirty`, `mergeable`, `files[]` (`path`, `status`, `additions`, `deletions`), `touches_ci` — plus the additive `mergeable_reason`, and the additive `choices` (`targets[]` = the configured **targets** that exist as branches, in the config's order; `remotes[]` = `[publish] remotes` verbatim) that the **Changes sheet**'s two pickers read. It is a **host** read (never a container), it writes no ref and no working tree (`merge-tree --write-tree` writes an unreferenced tree object, which is its documented cost), and `dirty` uses the same definition of work as the **WIP snapshot**. Its machine names are `changes::Changes::read`, `changes::Choices` and `http::changes`; its second route is the **Unified diff**.
_Avoid_: Diff viewer, explorer, file tree

**Changes sheet**:
The **Session screen**'s folded section for reviewing and landing a session's branch (spec item 12's UI): a *Changes* toggle, the file list from the **Changes view** with each file's **Unified diff** behind a tap, the ahead and behind counts, the `touches_ci` warning, the target and **Merge strategy** pickers with the Merge button, the Publish button when the machine names a remote, and rule 3's conflict state with Resolve with agent. Its disabled reasons are the **Merge** route's own order — a `running` turn, then no target, then the session's uncommitted work — and its two prompts are ADR-0065 D4's and ADR-0064 D10's, so the shortcut and the refusal it pre-empts describe one next step. Its rules are `web/src/transcript.ts`'s functions — among them `mergeBlocked`, `countsLine`, `fileLine`, `ciWarning`, `publishVisible`, `publishQuestion`, `conflictLine`, `mergedNotice` and `publishedNotice` — with tests in `web/test/transcript.test.ts`, and its DOM is `main.ts`'s `changesSection`; no gate case may need a browser, so the gate measures that the artifact ships the sheet (ADR-0067).
_Avoid_: Changes panel, diff screens, review page, drawer

**Unified diff**:
The answer to `GET /api/sessions/{id}/changes/diff?path=`: `git diff <base_commit> <head>` as `text/plain`, optionally narrowed to one path. It is the **Changes view**'s second route, on the same repository, the same two-dot basis and the same four `409 no_worktree` refusals; `path` must be a member of `files[]` (anything else is a `404`, so a traversal is impossible by construction rather than by cleaning up), binaries are summary lines rather than bytes, and it is **commits only** — the working tree is the **WIP snapshot**'s reader. The body is capped at 256 KB (`changes::DIFF_CAP`) with a marker line naming what git printed, and the child is bounded (`changes::COUNT_MAX`) rather than buffered. Its machine names are `changes::diff`, `changes::Diff` and `http::changes::respond_diff`.
_Avoid_: Patch endpoint, file history, blame, diff viewer

**Mergeability**:
Whether a session branch would merge into its target without a conflict, asked with `git merge-tree --write-tree` (git 2.38+), which writes a tree object and touches no working tree. Three answers, not two: `true` clean, `false` a conflict (with the paths in `mergeable_reason`), and `null` with a sentence when the question could not be asked (no target, a git too old). It is not the delete's question — **Ahead** and the keep-rules ask "can I lose this branch?", which is a different question with a different function.
_Avoid_: Conflicts, rebase, apply

**Merge**:
Landing a session branch on a **Target branch**, on the server, never in a container. `POST /api/sessions/{id}/merge` with `{target, strategy?, message?, delete_session?}`; the answer is `{merged_commit, target, strategy}` and nothing about the session row changes, because a merge is neither a transition nor an event — except that `delete_session: true` runs the **Delete flow** afterwards, and then the row is `deleting` before the answer. Item 12's rules; all six are built. **Rule 1**'s two guards are the route's and refuse a `running` turn (`409 session_running`) and the session's own uncommitted work (`409 dirty_worktree`, the definition of work the **Changes view** calls `dirty`); every other row state is merged. **Rule 5** is the Delete flow entered with the fact that this request landed the branch. **Rule 6**'s 60-second timeout belongs to the hub's forwarding client, which this build does not have. Its machine names are `merge::merge`, `merge::Merged`, `http::merge` and `sessions::deletion`.
_Avoid_: Apply, integrate, land

**Merge strategy**:
Which of item 12's three shapes a **Merge** takes, as a type (`merge::Strategy`) because the strategies differ in *which commands run*: **Fast-forward** (`ff-only`, the default), `merge` (a commit with two parents, made in the **Temporary merge worktree**) and `squash` (one commit whose only parent is the old target and whose tree is the branch's). A fourth word is `422 bad_strategy`; an absent `strategy` is the default. The answer's `strategy` is the one that **ran**. A `merge` or a `squash` does not ask the fast-forward question — a target that has moved on is the case a real merge exists for.
_Avoid_: Mode, flavour, kind

**Temporary merge worktree**:
The detached worktree rule 2 makes a landing happen in: `<data>/merge/<id>`, at the target's commit, created with `git worktree add --detach`, removed afterwards **even on failure** — and removed *before* the target moves, because the move is what fails last. It exists so that a repository's working tree is never half-merged, and every command run in it carries `-c core.hooksPath=/dev/null` (hooks live in the **common** git directory, so a project's hooks are reachable from it) and holosmith's own identity. A leftover directory from a killed run is **removed, never refused**. Its machine names are `merge::MERGE_DIR` and the private `land`/`apply`/`clear`/`remove`.
_Avoid_: Scratch tree, merge checkout, sandbox

**Fast-forward** (`ff-only`):
The default **Merge strategy**, and the only one that needs no **Temporary merge worktree** and writes no commit: the target is moved to the session branch's tip, and refused with `409 not_fast_forward` if the target has commits the branch does not. The check is `git merge-base --is-ancestor refs/heads/<target> refs/heads/agent/<id>` — an exit code that *is* the answer — and where the write lands is decided by **which checkout holds the target**: nowhere → `git update-ref refs/heads/<target> <new> <old>` (a compare-and-swap, so a target that moved is the same refusal), the project's own checkout → `git merge --ff-only <new>` there (`409 target_dirty` when local work would be overwritten), anywhere else → `409 target_checked_out`, because in practice that is a session's worktree with a container working in it. All three strategies move the target **this** way: a `merge` commit descends from the target, so its landing is a fast-forward of it too, and there is one way to move a ref. Every `git merge` it runs carries `-c core.hooksPath=/dev/null`, so a project's hooks never run on an agent's behalf. One per project at a time (`merge::Merges`), on the host.
_Avoid_: Rebase, cherry-pick, reset, squash

**Conflict**:
A landing git could not reconcile, which is rule 3's `409 conflict`: the merge is aborted — the **Temporary merge worktree**'s removal *is* the abort — nothing changes in the project repository, and the paths travel in the envelope's additive `conflicts` key (the only error response with a payload besides `code` and `message`). The paths are read from the **index** (`git ls-files --unmerged -z`), never from a diff, so a repository's `diff.external` or a textconv driver cannot answer the question. The Changes sheet's Resolve-with-agent affordance prompts the session to merge the target into its branch and retry.
_Avoid_: Clash, unmerged state, half-merge

**Publish**:
Pushing a session's branch to a configured remote, on the server, as **the host's own git**. `POST /api/sessions/{id}/publish` with `{remote, branch?, confirm:true}`; the answer is `{remote, branch, commit}`, and `commit` is the branch's tip **read before** the push. `branch` names the **destination** ref — the ref pushed from is always the session branch, so the refspec is `refs/heads/agent/<id>:refs/heads/<branch>` — and an absent `branch` means both are `agent/<id>`. The push runs in the project repository with the server user's environment inherited, so the host's credential store is the only credential there is; containers never hold one. It carries `-c core.hooksPath=/dev/null`, `--no-follow-tags` and `--porcelain`, and it **never force-pushes**: the refspec has no `+`, and a remote that refused is `409 push_rejected` rather than a retry. An empty `publish.remotes` disables the endpoint (`403 publish_disabled`). Its machine names are `publish::publish`, `publish::Pushed`, `http::publish` and `config::Publish`.
_Avoid_: Deploy, release, ship, push (a push is git's verb; the route is a **Publish**)

**Protected name**:
A destination a **Publish** never writes, whatever the config says: `main`, `master`, and anything under `release/` — one constant (`publish::PROTECTED`) and one two-arm predicate, so `release-notes` is an ordinary branch name and `release/1.0` is not. `422 protected_branch`. It is not the same list as a **Target branch**: a machine may merge into `trunk` and must still never push `main`, which is why a destination naming a configured target is its own refusal (`422 target_not_pushable`, item 12's "push it from the host").
_Avoid_: Forbidden branch, reserved ref

**`touches_ci`**:
Whether a session's diff changes CI configuration or a hook directory, which warrants a warning before publish. One constant (`changes::CI_PATHS`) and one predicate (`changes::touches_ci`, which the Changes sheet's publish warning reads — the **Publish** route itself reads none of it, because a route that carried a flag it never computed would be claiming a diff it did not look at): directory prefixes (`.github/`, `.gitlab/`, `.circleci/`, `.buildkite/`, `.woodpecker/`, `.husky/`, `.githooks/`) and file names matched on the last path segment (`.gitlab-ci.yml`, `.travis.yml`, `Jenkinsfile`, …). An **added** file counts like a modified one; `.git/hooks` is not in the set because a diff can never contain it.
_Avoid_: CI flag, risk flag

### Network and credentials

**Egress network**:
The machine's own, **not** internal Docker network — `egress` — that the proxies are attached to, so a
container's only way out is through something this build controls. It is created once at startup on a Docker
run, and its absence is a `warn` rather than a refusal because a session's own network step already fails with
a message about itself. Its machine name is `docker::EGRESS_NETWORK`.
_Avoid_: Proxy network, outbound network, dmz

**Self-test**:
The startup measurement of a machine's isolation: one probe container on a temporary internal network tries to
reach the internet, the host, and the egress proxy, and the verdict is the probe's exit code. `Passed` (nothing
reached, a `debug` line), `Unknown` (the probe could not run: one `warn`, the boot continues) and `Failed`
(something was reached: the boot **refuses**, through a `preflight::Complaint`). A *refused* connection counts as
reached — a reset proves the host answered — which is the distinction the test rests on. The proxy target is
what makes **the off case** measured rather than assumed: `egress-proxy` is the proxy's network **alias**, so on a
network nothing is joined to it does not resolve, and a proxy that answers there is a finding of its own (it means
a session that asked for no internet access would reach one anyway). The probe runs **twice on that network** —
once bare, once with the proxy joined — because a silence is only evidence if the alias answers the moment
something is attached; the second run is a `debug`/`warn` line and never a verdict, since a proxy that will not
join fails a download rather than a session. Its machine names are `selftest::run`, `selftest::Outcome`,
`selftest::PROXY_TARGET`, `selftest::KEY_PROXY_TARGET`, `selftest::pair`, `selftest::key_pair` and
`templates/selftest-probe.js`. **Amended by ADR-0099:** the MCP proxy's alias is one of the addresses nothing may
reach (`selftest::PROXY_TARGETS`), because it is joined by the same condition the egress proxy is.
_Avoid_: Health check, smoke test, probe

**Key proxy**:
A **mode of this binary** (`holosmith proxy key`), run as the `hs_key` container on the `egress` network and
joined to every session network under the alias `key-proxy` — unconditionally, because a model call must work with
Internet access off, which is why a **tool key** is spent by the **MCP proxy** instead of by a route here. Pi is
configured with
`http://key-proxy:8080/<provider>` and a per-session **dummy key**; the proxy validates that dummy against
`<data>/secrets/keys.toml`, swaps in the provider's real key in the header that provider's **API shape** uses, and
forwards the request over TLS. The provider is selected by the first path segment from a fixed table
(`key::PROVIDERS`), and a row that serves more than one API names a base path **and** a header per **API shape**,
selected from the endpoint tail the model's client appends — so a request cannot name its own host or port, and
neither forwarded path comes from the request. It logs one line per request with the session, the provider, the
host and the bytes. Its machine names are `keyproxy::Route`, `container::KeyProxy`, `key::PROVIDERS`,
`key::Shape`, `key::KEY_PROXY_NAME`, `key::KEY_PROXY_ALIAS` and `key::KEY_PROXY_PORT`.
_Avoid_: Auth proxy, gateway, sidecar

**API shape**:
One API a provider serves on its host, as `key::Shape`: the endpoint the model's client appends to the `baseUrl`
(`/v1/messages` for an `anthropic-messages` model, `/chat/completions` for an `openai-completions` one), the base
path that provider publishes the endpoint under, and the header the shape's client sends the key in. It is a
property of the **model**, not of the provider: pi's bundled catalog is the only component that knows it, and it
says so in the path it appends, which is why the key proxy selects the shape from the request's tail rather than
from a provider id that would have to carry catalog metadata. A row's shapes are constants
(`key::Provider::shapes`, empty for every row but `opencode-go`), and an endpoint no shape names keeps the row's
own base path and header.
_Avoid_: Provider variant, API dialect, protocol

**Dummy key**:
The per-session throwaway credential the agent holds instead of a real key. It is minted by
`key::Store::dummy_for`, stored in `<data>/secrets/keys.toml`'s `[sessions]` table, written into the session's
`pi-home/models.json` as a literal `apiKey`, and revoked when the session is deleted. It has no spending power
outside the key proxy, which is the point: the real key never enters a session mount, an environment variable or
the agent's directory.
_Avoid_: Session key, placeholder, fake token

**Tool key**:
A real credential for one tool's host rather than for a model provider — one row of `key::TOOLS` per host, `linear`
at `mcp.linear.app` today — stored in the **secrets file** under `[tools]`, set by `key set <id>`, spent by the **MCP
proxy** and forgotten by `key revoke <id>`. A tool is not a provider: it has no catalog row, it is never the machine's
default, and nothing in `models.json` names it. Its key lives in the store and not in a session's own `pi-home`
because a file inside a session mount is a file the agent can read, and the proxy that swaps the real value in — with
the dummy the session carries, as it does for a model — is a container of its own (ADR-0098, ADR-0099). The store is
read from disk per request, so `key set` rotates the key with no restart.
_Avoid_: MCP key, integration key, tool credential, provider

**MCP proxy**:
A **mode of this binary** (`holosmith proxy mcp`), run as the `hs_mcp` container on the `egress` network, and joined to
a session network **by the egress proxy's condition** — only when the session's row allows Internet access, which is
what keeps ADR-0046's "the checkbox is topology" true for a **tool key**. A tool's MCP client is configured with
`http://mcp-proxy:8090/<tool>/<endpoint>` and the session's **dummy key**, which is the entry the backend writes into
the session's **MCP server** file on every start while `[linear] mcp` is not `off`; the proxy selects the tool row and
endpoint from `key::TOOLS`, swaps in the stored key in the header that row names, and forwards over TLS through the
shared plaintext-to-TLS relay (`relay`). The method and every header that is not hop-by-hop or a credential pass
through, so `POST`, `GET` (an event stream), `DELETE`, `Mcp-Session-Id` and `MCP-Protocol-Version` all reach the host,
and the answer is streamed
rather than held. It mounts the key store's directory read-only, as the key proxy does, and its whole reason for a
third container is that being on the key proxy would make a tool's host reachable with Internet access off
(ADR-0099). Its machine names are `mcpproxy::{Route, MCP_PROXY_NAME, MCP_PROXY_ALIAS, MCP_PROXY_PORT, CLIENT_FILE}`,
`container::McpProxy` and `relay::forward`.
_Avoid_: Tool proxy, integration proxy, MCP gateway

**MCP server (the session's)**:
The `holosmith-linear` entry in the file a session's agent reads, `<data>/sessions/<id>/pi-home/mcp.json`, written by
the backend on every start from `[linear] mcp` and removed when that key is `off`. It is named for the machine rather
than for the tool because pi gives a **project** entry precedence over a global entry of the same name: a session's
file is the global scope, so a server called `linear` here would be the one a repository's `.pi/mcp.json` replaces
with a public host a session cannot reach (ADR-0102). It is one streamable-HTTP server: its
`url` is the **MCP proxy**'s alias and port with the tool table's endpoint (`http://mcp-proxy:8090/linear/mcp`, or
`/linear/mcp/readonly`), its `Authorization` header carries the session's **dummy key**, and its `exposure` is
`deferred`, so a server with dozens of tools is reached by one `tool_search` call rather than declared in every
prompt. It is a convenience and not the gate: a session with Internet access off resolves no `mcp-proxy` at all,
which is why `off` writes no file rather than a disabled entry (ADR-0100). Its machine names are
`mcpproxy::{client_config, CLIENT_FILE, SERVER_NAME}` and `config::LinearMcp`.
_Avoid_: MCP config, MCP endpoint, tool gateway, linear.json

**Egress proxy**:
A **mode of this binary** (`holosmith proxy egress`), run as the `hs_egress` container on the `egress` network
and joined to each session network that allowed internet access. It is the only route from a session network
to the internet: `CONNECT` to port 443 only, allow-listed names only, and never a destination that resolves
into the machine. It logs one line per answered request with the session, the host and the bytes. Its machine
names are `egress::Rules`, `container::EgressProxy`, `container::PROXY_NAME` and `container::PROXY_ALIAS`.
_Avoid_: Firewall, forward proxy, gateway

**Allow-list**:
The set of **exact** hostnames the egress proxy will tunnel to (`[egress] allow`). A subdomain is a second
entry, because a suffix match is the wildcard `config validate` refuses. It **should** never contain a provider
host — a model call goes through the key proxy — and nothing checks that for an operator: what holds the two
apart is that the shipped list is empty, that provider calls and MCP calls are kept off this route by
`NO_PROXY=key-proxy,mcp-proxy`, and that a review of an `[egress] allow` change is a review of where a session may
send data.
_Avoid_: Whitelist, permitted hosts, domain filter

**Proxy username**:
The session id a request carries as its `Proxy-Authorization` username — and therefore the session id in the
container's `HTTPS_PROXY` (`http://<id>@egress-proxy:3128`). It is attribution, not authentication: the
password is empty on purpose, because nothing checks it and a secret in an environment variable is what
spec item 2 forbids. `egress-proxy` is the proxy's network **alias**, not its container name.
_Avoid_: Proxy auth, proxy token, credentials

**Session network**:
The private internal Docker network one session's container joins: `agents_<id>`, created `--internal` so that
nothing on it has a route out — no internet, and no way to another network's gateway. Nothing else joins it.
Its machine names are `container::network_name` (the `agents_` prefix, spec item 2) and
`docker::create_internal_network`. **Measured**: an internal network still *reports* an IPAM gateway, and that
gateway answers from inside it (ADR-0044) — so "no route out" is the property, not "no gateway"; the proxies of
those stories are what a container's only way out runs through.
_Avoid_: Agent network, container network, sandbox network, bridge, net

**Internet access**:
The per-session choice of whether the machine's egress proxy is joined to the session's own network
(`sessions.network`; `network_default` is only the create form's starting state, never a body's default). **Off by
default.** It is **topology, not configuration**: a session's container carries the same `HTTPS_PROXY` either way,
and what changes is whether anything answers on that address — so "off" means nothing outside the machine is
reachable. The **boot** measures the proxy's half of that (a network nothing is joined to reaches nothing, and
joining the proxy is what changes it) and `case_internet_toggle` measures a **session's** (the row's choice, the two
networks it produces, and the same choice after a resume). Its machine names are `sessions::NewSession::network`,
`DockerBackend::apply_proxy` and `selftest::PROXY_TARGET`; the phrase an operator reads is `transcript.ts`'s
`networkText`.
_Avoid_: Network flag, online mode

**Control listener**:
The HTTP listener that serves the app and the API.
_Avoid_: API port, main port

**Preview listener**:
A second HTTP listener that serves only session previews, on its own origin.
_Avoid_: Preview port, proxy port

**Control origin**:
The origin of the control listener, spelled the way a browser spells it: scheme and host, plus a port only when it is not the scheme's default (`Origin::with_port`).
_Avoid_: App URL

**Preview origin**:
The origin of the preview listener. Never the same as the control origin.
_Avoid_: Preview URL

**App shell**:
The page the control listener serves at `/`: the app's name, version, role and uptime, read from the health endpoint. It holds no sessions yet.
_Avoid_: Home page, landing page, index, SPA

**Health endpoint**:
`GET /api/health` on the control listener: name, version, role and uptime of the running binary, and the one endpoint no role check applies to. Never the same thing as `holosmith status`, which also asks other machines.
_Avoid_: Status, ping, heartbeat, healthcheck

**Guard**:
One of the four checks the control listener makes on a request that is not a health probe: the Host allow-list, the control origin, the JSON client header, and the owner. A route cannot skip them.
_Avoid_: Filter, middleware, auth

### Operations

**Status command**:
`holosmith status`: one `key value` line per fact about this machine — its role, its version, the running
server's uptime, one count per session status, whether each of the three proxies (`hs_egress`, `hs_key` and
`hs_mcp`) is running, and the last health of every machine registered with it. Each value has three arms, `measured`,
`unknown: sentence` and `fail: sentence`, and only `fail` changes the exit code. Its machine name is `status::Report`.
Never the same thing as the health
endpoint: the endpoint answers about one running binary, and this command **reads** the host registry for the others
— `machines <n>` and one `machine <name>` line per row, through a read-only open of the table, so no server has to be
running and no probe is made. Those facts are the last probe's, which is as old as the boot (ADR-0074 D5), and
`checked <n>s ago` is the sentence that says so; `hosts::facts` is the one function this command and `holosmith hub
host list` share, so a machine reads the same in both.
_Avoid_: Health, healthcheck, ping, machine state

**Uptime**:
How long the **running** server has been up, in seconds, as its own health payload reports it (`uptime_s`, from
`Runtime`). It is a fact about a process rather than about a machine: a stopped server has no uptime, a rebooted
machine starts a new one, and `holosmith status` prints `unknown:` with a sentence when nothing answers rather than
guessing from `/proc` or from systemd.

**Uninstall**:
`holosmith uninstall [--purge]`: the inverse of a **deploy**. It removes the unit, the
three proxies (`hs_egress`, `hs_key` and `hs_mcp`) and the machine's `egress` network, and **keeps** the data root,
the projects and every session's own container and network; `--purge` also removes the data root (and the containers
and networks the rows named), and refuses while a session is live unless `--force`. Its lines carry four words of its
own — `removed`, `kept`, `nothing`, `failed` — not the deploy's four. Its machine name is `uninstall::Report`.
_Avoid_: Teardown, remove, destroy, deploy --reverse

**Session toolchain**:
What a session's container carries of the compiler its tree is written in, as part of the **fixed** set: rustc, cargo,
rustfmt and clippy at the version `pins/rust.txt` holds, the musl target, and its musl.cc cross linker. There is no
package key and no toolchain label: everything a recipe installs is fixed, so no config key removes it and none moves
its version. The analogue of the **pinned pi version** for rust is that pin file, whose one line is the base's whole
reference — tag and digest — and which every recipe with a rust stage takes as `ARG HOLOSMITH_RUST_IMAGE`, so no
recipe holds the digest and a bump is one edit (ADR-0118). For this repository that recipe is a **project image**'s,
`docker/Dockerfile`, which is what makes this tree the first project to bring a recipe of its own (ADR-0126). A session
can therefore run `cargo fmt`, `cargo clippy`, `cargo test`
and `npm test` (ADR-0105) out of the **Vendored crate set** it carries too; what it does not have is a Docker daemon,
so `scripts/verify-in-container.sh` is what runs `scripts/verify.sh` in that image on the host's daemon (ADR-0109),
where the container-shaped integration binaries measure instead of printing a `SKIP`.
_Avoid_: Agent toolchain, build toolchain, dev container, rust image (there is no variant image)

**Vendored crate set**:
The crates this tree's `Cargo.lock` names, unpacked by `cargo vendor --locked` into `/opt/cargo-vendor` **inside this
project's image**, with `/.cargo/config.toml` replacing crates-io with that directory and `net.offline = true`. It is what
makes a session's `cargo build --locked` work with no flag and no network: it ships, nothing mounts it, and nothing is
fetched. `/opt/cargo-vendor/.holosmith-cargo-lock` is the digest of the lock it came from, which is how an image's
vendored crate set is compared with a tree's. It is the lock's set and nothing else, so a session cannot add a crate —
a new dependency is a lock edit and a rebuild of the image (ADR-0106). Its npm half is the **Npm cache**:
`/opt/npm-cache`, filled from `web/package-lock.json`, read by `npm ci` because `npm_config_cache` and
`npm_config_offline` say so.
_Avoid_: Vendor directory (the path, not the idea), vendor set (the same idea under a third word: say the
**Vendored crate set**, or `crate set` as its short form, which is what `HOLOSMITH_CRATE_SET` and
`scripts/check-crate-set.sh` are named for, while the six files a build context carries **to produce** that set are the
**build context** and not a crate set), registry cache, warm registry (a host's `$CARGO_HOME` mounted into a test,
which is what this replaced), offline bundle

**Npm cache**:
`/opt/npm-cache` in this project's image: the tarballs a session's `npm ci` installs from, filled at image-build time out of
`web/package-lock.json` and read with no flag because `npm_config_cache` and `npm_config_offline` name it. It is root's
and read-only for a session, which is why `npm_config_logs_dir=/tmp/npm-logs` is set: npm's default is `<cache>/_logs`,
and a cache a session cannot write is an npm that fails before it installs anything. It is the **Vendored crate set**'s
other half (ADR-0106).
_Avoid_: npm store, package cache

**Release build**:
The pair `scripts/build.sh` leaves in `dist/<triple>/`: `holosmith` and `holosmith.sha256`, the digest file holding
`<digest>  holosmith`, the shape `sha256sum -c` reads. That pair is what a promotion reads, and `releases/<tag>/` holds
it once the candidate is live. A directory holding the same bytes again is left alone, and one holding a different
binary for the same tag is refused with both digests named. Safe, not trusted: the diff review is the gate.
_Avoid_: Build script (that is the command, not its output), compile step

**Version**:
The semantic version of the `holosmith` binary itself, such as `0.1.0`. It is not a Release and never a synonym for one. Kept in `VERSION` at the repository root and nowhere else: `build.rs` reads it into the binary, and both manifests hold `0.0.0` so that a bump never moves `Cargo.lock`, whose digest a promotion's crate-set check compares against this project's image's.
_Avoid_: Release, build, build number

**Git tag**:
The tag the binary was built from, or the short commit sha when no tag exists.
_Avoid_: Commit, release version, build id

**Pinned pi version**:
The one pi version that the build, `doctor` and the base image all read, kept in `pins/pi.txt` and nowhere else. Its machine name is `pi_version`, in the binary's output and in any later config key.
_Avoid_: Pi version, agent version, latest pi

**Migration**:
One numbered SQL file that changes the database schema, embedded in the binary and applied in order at startup. Forward-only: an applied migration is never edited and never runs twice.
_Avoid_: Patch, upgrade script, version script

**Contract migration**:
A migration that drops or renames something an earlier release still uses. It ships one release after the migration that replaced it, and only in a file marked as a contract migration, so a release that only expands can never contain one by accident.
_Avoid_: Cleanup script, destructive migration, breaking migration

**Schema version**:
The number of the newest database migration the binary embeds, which `version` reports and the database records.
The two can disagree, and `schema::verdict` is the one function that says what that means: a **recorded** number
below the binary's is migrated on open, and one above it is a database a newer release wrote — `serve` continues
(a rollback must not need a restore) and `doctor` refuses, and `Verdict::sentence` is the words both use.
_Avoid_: DB version, migration count, schema revision

**Previous schema**:
The schema the **previous release** shipped, kept as a real SQL dump in `docs/schema/previous.sql` and compared
with this build's as a subset by `tests/schema_previous.rs`: every table and column it names must still exist, so a
drop or a rename fails and an addition does not. It is not a migration and does not live under `migrations/`, and
refreshing it (`scripts/schema-snapshot.sh`) is a **release step**, so its diff is the record of what a release gave
up.
_Avoid_: Old schema, baseline schema, schema history

**Release**:
One built version of the binary, in its own directory under a **release tree**, with **`current`** pointing at the live
one. A release's directory holds exactly the two files a **release build** writes — `holosmith` and
`holosmith.sha256` — and its name is the git tag the binary itself reports (`version --json`'s `git_tag`), so a release
directory cannot be named after a build other than the one inside it. One tag holds one binary: a second, different
binary under the same tag is refused with both digests named. A binary run from a release directory reports that
directory's name as `version`'s `release` line — the **running file's** directory, which a hand-seeded copy of another
build answers without sharing its `git_tag`.
_Avoid_: Version (that is the crate's semver, not a release), build, deploy

**Release tree**:
`<root>/releases`, holding `releases/<tag>/` and the **`current`** symlink at `<root>/current`. It is inside the root
rather than a `/opt` of its own (ADR-0086), which is why a **deploy** writes the tree's files as the account that owns
them, needs no privilege for the tree itself, and escalates only the restart. `scripts/deploy.sh` is its **only
writer** (ADR-0134): an install and an upgrade write one release directory and switch; a repair measures the one it
already holds; a rollback switches back without writing one. Its **order** — the order the releases were written onto
the machine, newest first — is `Release::history`, which is also the order a **prune** keeps, and `holosmith version`
reports the release directory the running file is in while `doctor` reports the resolved path and whether the link is
intact. Its machine names are `release::Release`, `release::ROOT` and `release::running_tag`.
_Avoid_: Releases directory, install tree, versions

**`current`**:
The symlink systemd executes through: `<root>/current`, pointing at `releases/<tag>` **relatively**, so the tree can be
moved. A switch creates a staged symlink and `rename`s it onto `current`, which replaces the old target
in one step; a rollback writes back the target it read, verbatim. The unit's `ExecStart` names
`<root>/current/holosmith`, so a restart picks a switch up — and it is the bytes a run compares itself against, which
is what makes "the tree already holds these bytes" a **repair** rather than an install over itself.
_Avoid_: Pointer, live link, symlink target

**Candidate**:
One commit a **promotion** would make live: `[update] source`'s `master` with `master` checked out — a tree left on
another branch or on a detached `HEAD` is refused, not promoted — on a clean tree, named by `git describe --tags
--always` so the release directory is called after the tree it was built from. That sense only; the old second one
(`holosmith upgrade <binary>`'s artifact, printed as `candidate: <path>`) went with the verb (ADR-0134). It is
`candidate::Candidate`, and why this machine has none is `candidate::Refusal`. A **Release** is neither: it exists once
the candidate has been built into one.
_Avoid_: Source (that is the key, `[update] source`), target (that is a **merge**'s), pending release (nothing is a
release until it is built), artifact (that is what a build left)

**Promotion**:
Moving a candidate **release** to live, as a `scripts/deploy.sh` run whose **candidate** is `[update] source`'s clean
`master`: a pass of the **gate** (`--with-gate`), a **smoke run**, the two **image builds** when their labels say so, a
**drain**, the release directory written, **`current`** switched, the unit restarted and a twenty-second `/api/health`
poll for a process **younger than the restart** — then, if it does not answer, one automatic **rollback** and one more
poll, and if it does, one **prune** of the release tree. Every refusal leaves the machine as it found it and says so; a
failure *after* the drain leaves it draining, which the sentence names.
_Avoid_: Deploy (that installs, repairs, upgrades or rolls a machine back), rollout, release

**Update**:
The **press**, and not a verb: `POST /api/update` starts one **promotion** from the app's Service screen, whose job is
the candidate tree's own `scripts/deploy.sh --with-gate` in a transient user unit, and `GET /api/update` answers the
**deploy report** and the log after the restart the job performs. The route's refusals run in one order — the body's
two shapes, a hub's `403 update_disabled`, `[update] enabled` false, a machine that never deployed (`409
not_deployed`), a manager below the systemd floor (`409 systemd_too_old`), no candidate (`404 no_candidate`) and a
commit `master` has left (`422 stale_candidate`) — and the **candidate** is `[update] source`'s clean `master`. No
verb is named on the command line the job runs, which is the point: a promotion is a deploy a machine can also be
handed by hand.
_Avoid_: Self-update (nothing is downloaded), `holosmith update` (there is no such command), rebuild (the gate builds)

**Could not verify**:
The ending for a gate that reached **no verdict about the tree** — the report's `state: could-not-verify`, and
`scripts/deploy.sh`'s word for it — and it is an ending with its own next act rather than a synonym for a failure:
nothing was promoted, and what is wrong is the machine or the run rather than a file to change. The gate's own statuses
that end it are 2 (the wrapper refused to start), 125 (`docker run` failed), 126 and 127 (a command in the container
missing or not executable), 137 (the kernel killed it) and any status none of the map names; and beside those, **4**,
which is a build that could not fetch a source it pins: the two recipes download the musl cross toolchains from
`musl.cc` while the image builds, so that host being away is an image phase failing with 4, `scripts/verify.sh`
printing `UNREACHABLE <case>` and exiting 4, and this ending here — the one status the run **forwards** rather than
folding into 2. A `SKIP` is not it: a skipped case leaves the gate green, and this one measured nothing at all
(ADR-0111). The other two endings are **verified** (the gate's 0) and **refused** (its 1).
_Avoid_: Refused (a verdict about the tree), failed, skipped, unverified (the adjective this noun is not)

**Prune**:
An **upgrade**'s last phase: `releases/` is kept at `keep_releases` directories, taking the **live** release and
the one behind it — the **rollback** target — first, then the newest of the rest. It runs only when the release is
live, so an upgrade that rolled back removes nothing, and a prune that cannot delete is a warning on stderr rather
than a failed run. Only `Release::history`'s entries are candidates: a directory whose name is not one path
segment or that holds no `holosmith` is not a release and is never touched, while a hand-seeded directory that *is* one
is prunable like any other. `keep_releases` is the count, its floor is 2, and `Release::prune` is the rule.
_Avoid_: Cleanup, rotation, retention (that is the backups'), garbage collection

**Rollback**:
Pointing **`current`** back one **release**, restarting and polling again — what an **upgrade** run does by itself when
the candidate does not answer, and what `scripts/deploy.sh --rollback [--to TAG]` does on demand (ADR-0134). "One
back" is the tree's own order (`Release::history`, newest first by **mtime** — a tag is `git describe`'s answer and
does not sort), so the target is the newest release **strictly older** than the live one unless `--to` names another;
it drains first (joining a drain already in progress, where an upgrade refuses one), and the switch is followed by
`systemctl --user restart` and a `/api/health` poll for a process **younger than the restart**. It installs nothing and
writes no release, and the database is never restored: the migration rule is what makes switching back safe. A
rollback whose own health check fails says so with a stated next step and does **not** switch again.
_Avoid_: Revert, downgrade

**Smoke run**:
`holosmith smoke [--binary PATH] [--root DIR]`: spec item 10's second step as one command, and a **promotion's**
go/no-go. It starts the binary `--binary` names as a `serve` with a **smoke config**, builds the **smoke image** from
that binary, creates a session whose container runs the helper with a **fake pi** on its terminal, and judges three
facts: the log's first line is the **launch line** naming the helper's protocol and pi's flags, the terminal's bytes
follow it, and the row ends `stopped` with `pi_exit` — then it deletes the session and measures that its container and
network went with the row. It exits **0** (passed), **1** (a measurement failed, including the image build) or **2** (it
could not run here: no daemon, no `git`, a binary that is not this machine's). Its machine names are `smoke::run`,
`smoke::Outcome`, `smoke::assert_terminal`, `smoke::Report` (its `bytes` and its `reason`) and `smoke::LABEL_RECIPE`.
It makes no provider call, so the **key proxy** is started and joined and never exercised; the smoke image is not what
a promotion ships. **What it gave up** is a turn: it asserted the frames a recorded turn produced, and there are no
frames now (ADR-0137).
_Avoid_: Smoke test (that is the step, not the command), self-test (that is `doctor`'s network measurement), canary,
healthcheck

**Smoke config**:
The config file a **smoke run** writes before it asks the daemon anything, under its root: role `server`, backend
`docker`, `control_listen = "127.0.0.1:0"` (the port is the kernel's), a `preview_listen` picked by a bind-and-drop,
both roots under the run's own directory, `base_image` = the **smoke image**, `container_prefix` and `network_prefix`
both `smoke_`, the disk floor and the per-session cap off, `idle_stop_min` 0 and `max_live_sessions` 1. "Cannot touch
real state" is those four settings **and** the five names the two prefixes compose.
_Avoid_: Test config, temporary config, sandbox config

**Smoke image**:
`holosmith-smoke:<version>`, which a **smoke run** builds from the candidate's own bytes: the **base image**'s
digest-pinned node base, `COPY holosmith`, and `/usr/local/bin/pi` a wrapper onto `holosmith container fake-pi "$@"`
(`crates/holosmith/images/smoke.Dockerfile`, embedded like the two product recipes). Nothing is installed on it — the
**fake pi** replays records — and node stays because the boot's network self-test probes `base_image` as `node -e`.
Labelled `org.holosmith.smoke-recipe-sha256` with the SHA-256 of (recipe ‖ candidate bytes), so a changed recipe or a
different candidate rebuilds and the same candidate again does not. It is not one of the **image build**'s two: a
promotion never ships it, and a deploy's images phase does not build it.
_Avoid_: Test image, session image (that is the product one), fake image, mock image

**Recorded turn**:
`crates/holosmith/fixtures/smoke-turn.jsonl`: one header line (`{"type":"fixture","version":1,"schema":8,"recorded":
"","turn":"tool"}`) and then the `pi-turn-tool.jsonl` **verbatim** — `agent_start`, deltas, one tool round
trip, non-zero usage, closing `agent_settled`. Embedded in the binary (`include_str!`) because the container runs the
candidate and has no file to read, and its header's `schema` is compared with `schema::SCHEMA_VERSION` by a test, so a
schema change is a failure naming both numbers rather than a surprise at a promotion. At run time a newer header is
refused and an older one replays with one printed note. It is a *recording plus a header*, not a hand-written fixture:
a second test asserts the body is byte-identical to the file.
_Avoid_: Fixture, test data, sample session, golden transcript

**Remote deploy**:
A deploy that runs on **another machine**: `scripts/deploy.sh --ssh user@host` copies **four files** — this script, its
two templates (`scripts/deploy/config.toml.in`, `scripts/deploy/holosmith.service.in`) and the artifact this machine
already has — to the target, reads all four digests back **there** with one `sha256sum`, compares them with the bytes
that left, and runs the same script there as the ssh login's own account, so the mode, the phases and the flags are the
target's own. The copy is a **checkout-shaped tree of four files** at
`$HOME/.cache/holosmith/deploy-<first 12 hex of the artifact's digest>` — `<dir>/scripts/deploy.sh`,
`<dir>/scripts/deploy/{config.toml.in,holosmith.service.in}` and `<dir>/dist/<triple>/holosmith` — because `repo_root`
is derived from `BASH_SOURCE` and every `$repo_root/…` then resolves on the target by the same rule it does on a
checkout. **The templates travel because the script renders the config and the unit from them**: a copy of the script
alone would install a machine whose unit nothing could write. The architecture is compared **before** a byte is sent
(the artifact's `e_machine` against the target's `uname -m`), `--role` is the half the target installs (`auto` is
refused, because the config that would answer it is the target's), and a run that fails before the fourth child has
executed nothing there. Its machine names are the script's `remote_deploy`, `ssh_copy`, `verified_copy`, `elf_machine`
and `remote_line`.
_Avoid_: Remote install, push, upload, scp

**Deploy phase**:
One unit of work a **deploy** run prints and can stop at: a mode's list in order, `install` ten, `upgrade` eleven,
`rollback` eight, `repair` three, with `gate` in front of whichever a `--with-gate` run has. A phase is a **state
read** and an **apply** — the read says whether the work is already done, the apply does the missing part, and a plan
prints the read — and each reports one of four words: `ok` (nothing to do), `changed` (did it), `skipped` (did not run
or could not finish, and the sentence says which) and `failed` (stops the run). `skipped` has two reasons and both are
"no work here": a `--role hub` run builds no images and a plan runs nothing. A phase's **apply never escalates**: it
prints the two `systemctl --user` commands as exact argv and a run whose unit is not that manager's is installed and not
started. `--root` is the **root** every phase's paths are built under.
_Avoid_: Deploy step (the numbered six-step report is gone), stage, deployment, install step

**Image build**:
One `docker build` this program runs, of which there are two shapes. The two **product** images, which
`scripts/deploy.sh`'s images phase builds — through `holosmith image build --product` — from the Dockerfiles embedded
in the binary: `holosmith-proxy:<version>`, the artifact on
`alpine` plus openssl, which the three proxies run; and `holosmith-base:<version>`, pi at the pinned version, node, git,
CA certificates, openssl and `procps` and nothing else, which is the session image for a project that carries no recipe
of its own, the base a project's recipe extends, and the value `base_image` defaults to (ADR-0114, ADR-0117,
ADR-0123). Their context is an archive holding the Dockerfile and the running binary, and it is a **build**, not a pull.
The second shape is a **project image**'s — `hs-<project>:<digest>`, which for this repository is `hs-holosmith` over
`docker/Dockerfile`, so the toolchain this tree needs is a project's recipe and not a third product image (ADR-0126):
the project root as a directory context, run lazily by the container step of the first session that needs it and by
`holosmith image build`, under a per-image lock and the machine's, with its whole log at
`<data>/images/<repository>.log` (ADR-0124). Either way a build has the internet and the session it produces does not.
Its machine names are `images::Kind`, `images::ensure`, `images::Input`, `images::proxy_image`/`images::base_image`,
`projectimage::{resolve, Build}` and `imagebuild::{ensure, ensure_base}`.
_Avoid_: Container image, docker image, image pull, base image

**Project image**:
The image one project's sessions run, resolved from that project's own tree: `hs-<project>:<digest>` when the project
carries a recipe at `<project root>/docker/Dockerfile`, and `base_image` when it does not. The digest is the SHA-256 of
the recipe's bytes and the base image's tag, so the whole currency question is whether that tag exists — no
`org.holosmith.*` label is written or read. The build context is the project root, which Docker filters by the project's
own `.dockerignore` when it has one, and the recipe is named with `-f` because Docker reads `Dockerfile` from the
context's own root. **The container step builds it when the tag is absent** — the base image first, the
project's tag after, one build at a time per machine — and `holosmith image build <project>` is that build on its own,
with `--force` as the only way to rebuild a tag the digest says is current (ADR-0124). Its machine names are
`projectimage::resolve`, `projectimage::ProjectImage`, `projectimage::Build` and `imagebuild::ensure`; nothing else may
compose the tag, and a recipe that cannot become one is a **refused project** (ADR-0123). What the digest does not cover
is the files the recipe copies: a `COPY Cargo.lock …` over a moved lock is invisible to it, and `--force` is the repair.
**The detection is the project's own check**, because Holosmith reads no project's vendored content and names no stale
image but its own: this repository's is `scripts/check-crate-set.sh` over the digest its recipe writes beside the crates
(ADR-0127), and a project that vendors content copies those two halves.
_Avoid_: Agent image (the product image ADR-0126 deleted), base image, custom image, per-project build

**Image label**:
One of the four `org.holosmith.*` values a built image carries — version, git tag, pinned pi and the SHA-256 of the
binary it was built from — written by the Dockerfile from build arguments and read back by `images::outstanding`'s
skip rule (what `image build --product` and a deploy's images phase share) and by `doctor`'s `image` finding. The digest is what makes a **rebuilt** artifact a rebuild: `git
describe` is the same for two builds of the same commit, dirty tree included. A recipe's package set is a literal in
the recipe, so there is no label for it: an image built by a release whose recipe differed is stale through the
digest, which moves with the `include_str!`ed recipe. An image with no Holosmith labels is one another tool built
(`pi-agent:local`), which is a supported machine rather than a mismatch. Its machine names are
`images::LABEL_VERSION`, `LABEL_GIT_TAG`, `LABEL_PI` and `LABEL_BINARY`.
_Avoid_: Tag, annotation, metadata, image version

**Run record**:
`target/verify-run-<pid>/owner` — two numbers, a pid and that pid's starttime — written by `--claim` before a gate
run starts anything, so a run that is killed leaves a name behind instead of a tree with no owner. A record is
**live** when that pid is alive *and* its starttime still matches (a reused pid is a different process), and **stale**
otherwise; only a stale record's marked children may be killed (ADR-0089).
_Avoid_: pidfile (it lists pids and nothing about them), lockfile

**Gate marker**:
`HOLOSMITH_GATE_RUN`, the run record's directory, exported by `verify.sh` so every process a case spawns inherits it.
It is what makes a child findable by the next run without any spawn site remembering to register a pid, and it is
matched as a whole `NAME=value` element of the NUL-separated `environ`, so `verify-run-12` never matches
`verify-run-123`.
_Avoid_: tag, label, session id

**Doctor**:
The preflight and self-test command that decides whether a machine may run sessions: `doctor --quick` is the
list `serve` refuses on and the unit file's `ExecStartPre`, and `doctor --full` adds the network self-test,
the three proxies and the session image's pi version. Its exit code is non-zero iff a **finding** failed. Its
machine names are `doctor::run`, `Depth`, `Tools`, `Machine` and `Report`; the network self-test keeps its own
`selftest::Outcome`, which is the report's entry for that check and not a second vocabulary.
_Avoid_: Healthcheck, verify

**Finding**:
One check's answer: the check's word, whether it **passed**, **failed**, is **unknown** or is **information**, and the
sentence the operator reads. Only a failure changes `doctor`'s exit code; an unknown is "this check produced no
verdict about whether `serve` may run here", and its sentence says what was missing and what does need it. An
information is neither a verdict nor a failure — a fact an operator is better off knowing, such as a project whose
sessions have no compiler — and the word after the check is `info`.
_Avoid_: Result, verdict (`Verdict` is the schema's word), status, note (an information is a finding, counted in the tally)

**Admin socket**:
The local unix socket used for commands that must never be reachable over HTTP: `<admin dir>/drain.sock`, 0600 in a
0700 directory whose own protection is the whole authorisation. Its one verb is the **drain**.
_Avoid_: Control socket, IPC

### Notifications

**Web Push subscription**:
One browser's registration, stored in the `push_subscriptions` table as `endpoint`, `p256dh`, `auth` and
`created_at`: the endpoint it receives on, the two keys RFC 8291 encrypts to, and when this machine first heard from
it. It is the **browser's** material and not the machine's — `vapid.toml`'s pair signs, a subscription's keys are
sealed to — so it is rows rather than a file. Machine-wide, not per session: item 11's payload carries the session,
and a subscription that named one would be a registration no browser makes. Its machine name is
`push::repository::Stored`.
_Avoid_: Push target, device, client, subscriber

**Push endpoint**:
The capability URL a subscription's row is keyed by — `https://host[:port]/…` on a push service. Its **origin** is
the VAPID token's `aud`, and the URL itself never appears in a log line: anybody holding it can send to that browser.
_Avoid_: Push URL, push channel, subscription URL

**Notification**:
The message a subscription earns when a turn ends (spec item 11): a VAPID-signed, sealed body whose plaintext is
exactly `{host, session_id, kind}`. `host` is the sending machine's **Machine name** (`local` for a machine that has
none of its own), `session_id` is the row's id and `kind` is one of four
words — `error`, `turn_timeout`, `budget_exceeded` and `turn_finished` — the first three of which are words this
build already uses for the same fact. It is not sent while an SSE stream for that session is open, and the envelope
never carries a message's content. Its machine names are `push::Pusher::announce` and `push::Watcher::observe`
for the sender, and `web/src/sw.ts`'s `push` handler for the four sentences a phone shows.
_Avoid_: Push notification (the *module* is `push`; the thing a phone shows is a Notification), alert, message

**Application server key**:
The Web Push pair's **public** half, base64url, 87 characters — the `k=` of every VAPID token this machine signs and
the value a browser hands to `pushManager.subscribe`. It is public by design; the private half never leaves
`<data>/secrets/vapid.toml`. serves it as `GET /api/health`'s sixth key (`application_server_key`), read at
the moment of asking, `null` on a machine with no pair; `vapid::public_key` is the reader.
_Avoid_: VAPID public key, push key (a **Push subscription**'s `p256dh` is the browser's, not this)

**Installed app**:
Holosmith running from a home-screen icon rather than a browser tab: `display: standalone` from the **app manifest**,
or iOS's own `navigator.standalone`. It is not a second build — the same shell, served from the same origin — and
iOS delivers a **Notification** only to it, which is why the **Settings screen** says so.
_Avoid_: Native app, wrapper, home-screen shortcut

**App manifest**:
`/manifest.webmanifest`, shipped in the app and served as `application/manifest+json`: name, `start_url` and `scope`
`/`, `display: standalone`, the theme and background colours, and the **app icons**. Its shape is a node test's
(`web/test/push.test.ts`) and its served bytes are `case_pwa`'s.
_Avoid_: PWA config, web app config

**App icons**:
The four checked-in PNGs the app ships — 192 and 512 `any`, 512 `maskable`, and 180 for iOS's `apple-touch-icon`
link — because iOS will not take an SVG home-screen icon and Chrome will not offer an install without both `any`
sizes. Generated once, outside the build, and committed as bytes.
_Avoid_: Favicon (that is the separate SVG the tab shows), logo

**Service worker**:
The one script the app registers at `/sw.js` (scope `/`), built from `web/src/sw.ts` so its rules — the four
`kind` sentences, the sixteen-hex id rule, the flattened subscription body — are `web/src/push.ts`'s, typechecked and
node-tested like every other sentence. It handles `push`, `notificationclick` and `pushsubscriptionchange`, takes
over at once, and has **no `fetch` handler**: it caches nothing, because a cache is a second source of truth for a
page whose every value came from a response or a frame.
_Avoid_: Worker thread, background page, PWA script

**Settings screen**:
The app's third screen, at `/settings`: this machine's **Web Push subscription** state (one row, because there is one
control origin), the one control the browser's state allows, and the iOS home-screen sentence. It is a path of its
own rather than a section of the **Sessions screen** because a subscription belongs to the machine — and a machine
just installed has no sessions. What it *says* is `web/src/push.ts`'s and has a node test per sentence — the state
sentence and its detail, the button's label, the per-machine row, the two install sentences and the four a
notification draws; what the page adds (the heading, the busy label and the two refusals it makes about its own
failed request) is the DOM's, like every other affordance's.
_Avoid_: Preferences, config screen (the **Config** is the machine's TOML file, and this screen edits nothing in it)
