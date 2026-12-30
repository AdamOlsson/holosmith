# Holosmith

A single-operator system that runs coding agents in containers on machines you own, and lets you drive them from a phone.

## How to read this file

This file is large and read tools truncate it at 50 KB. **Do not read it whole.** Find the term in the
index below, then grep for its `**Term**:` line or read only that term's section. Use targeted reads.

## Term index

- [Compose deployment](#compose-deployment): Compose service; Image target; Proxy service; TLS proxy; TLS root; CLI service; Workspace service; Deployment checkout; Updater; Deployment state
- [Machines and roles](#machines-and-roles): Machine; Machine name; Preflight; Role; Server; Deploy; Service user; Root; Hub; Hub deploy; Deploy half; Deploy report; Tier; Phase line (retired); Progress line (retired); Host registry (retired); Hosts seed (retired); Host probe (retired); Machine trust (retired); Reach (retired); Local (retired); Forwarded request (retired)
- [Configuration](#configuration): Config; Config source; Project file; Data root; Projects root; Secrets file
- [Sessions and turns](#sessions-and-turns): Project; Session; Session name; Create; Idempotency key; Sessions screen; New-project sheet; Session screen; Computers screen (retired); Update screen; Update sheet; Update report; Update log; Update repair session; Update repair message; Terminal keys (retired); Sticky Ctrl (retired); Turn (retired); Abort; Turn generation (retired); Turn timeout (retired); State; Trigger; Transition; Stopped; Expected stop; Fetch class; Exit classification; Resume; Live session; Cap; Disk floor; Session disk cap; Evict; Idle stop; Sweeper; Startup reconcile; Stopped-session expiry; Delete flow; Session record; Delete sheet; Kept work; Unsaved work; Drain; Provisioner; Companion; Step; Backend; Container runtime; Device catalogue; Device fallback; Device notice; Stub backend; Fake pi; Agent process; Agent directory; Host resource; Skill source; Prompt-template source; Delegation extension; Box; Pane; Terminal channel; Mark; Grid; Recording; Chunk; Replay; First bytes; Launch generation; Launch line
- [Dictation](#dictation): Dictation; Dictation service; Terminal bar; Live draft
- [Events and history](#events-and-history): Event; Seq; Message snapshot (retired); Session log; Event writer; Stream; Last-Event-ID; Stream registry; Keep-alive comment; Coalescing (retired); Usage; Token budget (retired); Record (retired); Transcript (retired)
- [Work and results](#work-and-results): Worktree; Start lock; Session container; Session shape; Mounts; Refused project; Session branch; Base commit; Ahead; Unmerged; Behind; Target branch; WIP snapshot; WIP ref; Commit author; Project backup; DB backup; Changes view; Changes sheet; Unified diff; Mergeability; Merge; Merge strategy; Temporary merge worktree; Conflict; Publish; Protected name; `touches_ci`
- [Retrospective](#retrospective): Retrospective; Archived session file; Retrospective report; Retrospective screen
- [Network and credentials](#network-and-credentials): Egress network; Self-test; Key proxy; API shape; Dummy key; Tool key; MCP proxy; MCP server (the session's); Egress proxy; Allow-list; Proxy username; Session network; Internet access; Control listener; Control origin; App shell; Health endpoint; Guard
- [Operations](#operations): Status command (retired); Uptime; Uninstall; Session toolchain; Vendored crate set; Npm cache; Release build; Version; Git tag; Pinned pi version; Migration (retired); Contract migration (retired); Schema version; Previous schema (retired); Release; Release tree; `current`; Candidate; Promotion; Update; Could not verify (retired); Prune; Rollback; Smoke run (retired); Smoke config (retired); Smoke image (retired); Remote deploy; Deploy phase; Image build; Machine build cache; Project image; Image label; Run record; Gate marker; Doctor; Finding; Admin socket
- [The installed app](#the-installed-app): Navigation; Shell seed; Installed app; Service worker; App manifest; App icons

## Language

### Compose deployment

**Compose service**:
One top-level entry in the repository's `compose.yaml`: the unit Compose builds and starts. The stack has controller, broker, four session proxy services, `tls-proxy` and `dictation`, plus the profile-gated cli, workspace and updater services.
_Avoid_: Role image, container group

**Image target**:
A named final stage of the repository Dockerfile that produces one service image. A service's binary is compiled inside that image's build, not copied from a host build.
_Avoid_: Role recipe, build job

**Proxy service**:
One of the four long-lived session proxy Compose services on the `egress` network (`egress-proxy`, `key-proxy`, `mcp-proxy`, `pinned-proxy`) shared by all sessions. The broker attaches each existing proxy service to a session's private network; it does not start proxies. `tls-proxy` is the separate **TLS proxy** and is not a proxy service. The **dictation service** is neither a proxy service nor the **TLS proxy**; it is a fixed stack service on its own bridge network.
_Avoid_: Sidecar, per-session proxy

**TLS proxy**:
The fixed `tls-proxy` Compose service and its `holosmith proxy tls` mode, built from the root Dockerfile's `tls` target (`holosmith-tls:local`). It binds the `tailscale0` IPv4 address on port 443 with Caddy's internal CA, derives its site hostname from `https://` `control_origin` (port 443), forwards to the controller's configured loopback `control_listen` (default `127.0.0.1:8080`), and keeps its state and exposed relative `root.crt` symlink under `<data_root>/tls`. It fails closed without the tailnet interface, a valid HTTPS/443 origin or a loopback fixed-port `control_listen`, never falls back to `0.0.0.0` or another interface, injects no `Tailscale-User-Login` header, and is neither on `egress` nor attached to any session network (ADR-0213).
_Avoid_: Edge proxy, reverse proxy, ingress, TLS terminator, sidecar, TLS entry proxy, HTTPS entry, TLS entry mode

**TLS root**:
The public Caddy internal-CA root certificate exposed at `<data_root>/tls/root.crt`, a symlink relative to its state directory at `caddy/pki/authorities/local/root.crt`. Devices install it once as a CA; its private key stays host-only under `<data_root>/tls` (0700 directories, 0600 files). Moving the data root preserves it; deleting the data root creates a new root that devices must install again.
_Avoid_: Certificate authority, TLS cert, key store

**CLI service**:
The profile-gated Compose service that runs the main `holosmith` CLI with the mounted state, config, projects, credentials, Docker socket and host `/dev` tree read-only for operator commands. It is invoked with `docker compose --profile cli run --rm cli ...`.
_Avoid_: Host CLI, admin binary

**Workspace service**:
The profile-gated Compose service built from the pinned Rust, Node and musl toolchain image; it runs tests and the full gate from a checkout without a host toolchain. `scripts/build.sh` survives only as a test helper inside it.
_Avoid_: Dev container, build host

**Deployment checkout**:
The host clone of the Holosmith repository whose project root every deployment command runs from. An **Update** builds the local `master` of its deployment checkout.
_Avoid_: Source tree, install dir, deploy directory

**Updater**:
The ephemeral container the broker launches to apply an **Update**. It is its own binary and image, has its own Compose service, and holds the host Docker socket for the duration of one update.
_Avoid_: Update container, deploy script

**Deployment state**:
The last successful **Deployment checkout** commit recorded after an **Update**, from which **Rollback** rebuilds the previous stack.
_Avoid_: Release state, backup

### Machines and roles

**Machine**:
One computer running the single-machine Holosmith Compose stack: controller, broker, four session proxy services, `tls-proxy` and `dictation`.
_Avoid_: Node, box (not for a machine: the rectangle on a session's screen is the **Box**), instance

**Machine name**:
What a **machine** calls itself: the `machine_name` config key, `local` by default. `/api/health` reports it, but no row or page draws it as a label (ADR-0219 D2); there is no hub registry or forwarded-call path.
_Avoid_: Hostname, node name, display name, notification name

**Preflight**:
The checks a machine must pass before it can run a **session**: the Docker daemon answering `_ping` on
`docker_host`, git 2.38 or newer, and `min_free_gb` free on the data root. Each answers a **finding**, and its
failures are sentences that name the fix, printed by the controller at startup (which then refuses) and by `doctor`.
A check that cannot run — an `ssh://` daemon, a missing `git` — is a complaint rather than a pass. **Amended by
ADR-0044:** the network **self-test** is a fourth check with a different rule — "could not run" is one `warn`
and the boot continues, because it needs a container rather than a command. **Amended by ADR-0054:** a finding
is one value with two arms, so the preflight reports passes as well as failures and the boot prints the failing
projection of it. **Amended by ADR-0068:** the disk check's *measurement* moved to `disk` and two more
readers use it — the create and the resume, which answer `507 disk_floor` — while the four sentences here stay
the boot's and `doctor`'s, because an operator who taps *create* is not reading a startup check.
Its machine names are `preflight::{check, report, check_with, report_with}`, `Finding`,
`Outcome`, `Complaint` and `Check`.
_Avoid_: Sanity check, health check, smoke test (a **preflight** is not `doctor`, which is the command that
prints one)

**Role**:
Retired. A machine no longer has a hub, server or both role, and the `role` config key is removed: every machine runs the one single-machine Compose stack.
_Avoid_: Mode, type

**Server**:
Retired as a separate role. A machine that runs sessions is simply a **machine** running the single-machine Compose stack.
_Avoid_: Worker, agent host, runner

**Deploy**:
Building the Compose service images from a checkout and starting the single-machine stack with `docker compose up -d --build`. There is no deploy script, release tree, install/repair/upgrade mode, remote deploy or dry-run; an **Update** replaces the stack and drops running sessions.
_Avoid_: Setup, provisioning, bootstrap, onboarding, install script, rollout

**Service user**:
Retired. `holosmith` was the system account a machine ran the controller as and the owner of its **root** (ADR-0086), and
ADR-0088 deleted it together with every command that made it: a **machine** is the operator's own account — one uid,
no `useradd`, no `chown` and no `sudo -u`. A sentence that needs one is describing the shape ADR-0088 replaced.
_Avoid_: Service account, holosmith user, deploy user, run-as user

**Root**:
The fixed directory `/var/lib/holosmith` where the machine's state lives, owned by the operator's account: it holds `config.toml`, `data/` (including the operator-provided dictation model directory) and `projects/`. Compose mounts that same absolute path into `controller`, `broker`, `cli` and `tls-proxy` because the broker passes session paths to the host Docker daemon and `tls-proxy` writes `<data_root>/tls`; the four session proxies mount only the read-only `config.toml` (plus `data/secrets` for `key-proxy` and `mcp-proxy`), `tls-proxy` also mounts the root read-write (and `config.toml` read-only), the fixed **dictation service** mounts `config.toml` and its model directory read-only, `workspace` mounts the checkout and the Docker socket, and `broker` and `cli` also mount the host `/dev` tree read-only.
_Avoid_: Install dir, home dir, prefix, release tree

**Hub**:
Retired. Multi-machine hubs, peer forwarding and the host registry are removed; everything runs on one machine.
_Avoid_: Controller, orchestrator, gateway

**Hub deploy**:
Retired with the hub role; a machine runs one single-machine Compose stack.
_Avoid_: Hub install, hub setup

**Deploy half**:
Retired with the deploy script and the hub/server/both roles.
_Avoid_: Partial deploy, role upgrade, half-install

**Deploy report**:
Retired with the deploy script.
_Avoid_: Promotion report

**Tier**:
What measuring one of the gate's cases needs: `sandbox` needs no Docker daemon, so a daemon-free session's container
can measure it; `daemon` needs a reachable daemon, because its subject is a container, a session network, an image or a
machine deployed in one, so a daemon-free session prints one `SKIP` and returns there, while a host or a Sysbox
session's inner daemon measures it (ADR-0171 D3, ADR-0200); `network` is a `daemon` case whose measurement builds an
image through `run_build`, so the pinned source that build fetches has to answer and the gate's 4 is an ending it can
reach (ADR-0111, ADR-0179). **The gate answers it and nothing else does**: `scripts/verify.sh --list` prints
`<phase> <case> <tier>`, and a case that reads the column uses the gate's answer rather than keeping a list of
daemon-shaped cases. A `daemon` or `network` case carries one
`# daemon-only:` line naming the fact only a real daemon can show, and that line is what decides whether it can ever
move down to `sandbox` (ADR-0179).
_Avoid_: Mode (`in_session` is the daemon-free run's, not a case's), group, class, level, suite (that is the
worker and proof runs, one word per profile)

**Phase line** (retired):
The deploy script's one line per phase. The Compose stack has no deploy script and no deploy phase list; `docker compose`
and the gate print their own output.
_Avoid_: Deploy line, step, mark, report line

**Progress line** (retired):
The deploy script's narration on stderr while it worked. There is no deploy script; the gate's progress is its own
`ok`/`FAIL`/`SKIP` lines and Compose's output is Compose's.
_Avoid_: Log line, status line, output

**Host registry** (retired):
Retired with the hub and multi-machine features: there is no host table, no registry route and no per-host row.
_Avoid_: Host list, node table, inventory

**Hosts seed** (retired):
Retired with the host registry; no seed file is read and no registry is merged.
_Avoid_: Config sync, inventory

**Host probe** (retired):
Retired with the host registry; this machine probes no other machine's health endpoint.
_Avoid_: Health check, ping, uptime check (a **self-test** is this machine testing its own isolation, and a
**preflight** is a check that must pass before a session starts)

**Machine trust** (retired):
Retired with multi-machine hub forwarding; there is no peer machine relationship to authenticate.
_Avoid_: Peer trust, hub trust

**Reach** (retired):
Retired with the host registry; there is no row to mark reachable or unreachable.
_Avoid_: Status (a session has a state), health, uptime, online

**Local** (retired):
Retired as a registry concept. `local` remains the default `machine_name`, the label `/api/health` reports for this
one machine; there is no host registry row or peer name to reserve.
_Avoid_: Self, here, thisbox

**Forwarded request** (retired):
Retired with the hub: every request reaches this one machine's control listener and nothing is relayed to a peer.
_Avoid_: Proxy request, tunnel

### Configuration

**Config**:
The single TOML file of **machine** settings that the controller, broker, proxies and cli service read at startup:
addresses, roots, limits and allow-lists. It never holds a credential. It is `/var/lib/holosmith/config.toml`, and it
is not a **Project file**: that one is a project's, committed in its repository, and names the project's recipe
(ADR-0189).
_Avoid_: Settings, preferences, env

**Config source**:
Where the running config came from: the config file, or the built-in defaults when no file exists at the path that was tried. `config show` prints it on its second line.
_Avoid_: Config origin, mode, fallback

**Project file**:
A project's own `holosmith.toml`, committed in its repository at `<projects root>/<name>/holosmith.toml`: `name`, which
is generated from the directory name and never read, and `dockerfile`, the recipe's path from the project root —
relative, with no `..` — which replaces `projectimage::DEFAULT_RECIPE`. An unknown key is refused with the position that
fixes it (`422 project_file`), and an absent file or one naming a path that is not there means the project runs the base
image. Both writers commit it: `holosmith project add` into a clone (one commit ahead of the origin until it is pushed)
and `POST /api/projects` into a repository it makes. It is **not** the **Config**: that file is the machine's, holds
`projects_root` and is `/var/lib/holosmith/config.toml`. Its machine names are
`projectfile::{read, create, install, render, FILE}` and the resolver `projectimage::resolve` (ADR-0189).
_Avoid_: Project config, repo config, per-project settings, machine config (that one is `Config`)

**Data root**:
`/var/lib/holosmith/data` in the fixed deployment layout: the database, session directories, `secrets/`, the operator-provided dictation model directory (`dictation/`) and the **machine build cache**. Compose mounts `/var/lib/holosmith` at the same absolute path into `controller`, `broker`, `cli` and `tls-proxy`; the fixed **dictation service** mounts only `config.toml` and the model directory read-only.
_Avoid_: State dir, data directory

**Projects root**:
`/var/lib/holosmith/projects` in the fixed deployment layout: each project is a repository directly inside it and session worktrees live under `.worktrees/`. Compose mounts `/var/lib/holosmith` at the same absolute path into `controller`, `broker`, `cli` and `tls-proxy`.
_Avoid_: Repo dir, workspace root

**Secrets file**:
The file at `/var/lib/holosmith/data/secrets/keys.toml`, mode 0600, holding the provider API keys that the key proxy
uses (`[providers]`), the **tool keys** this machine holds (`[tools]`), and the per-session dummy keys it validates
(`[sessions]`). The config loader never reads it; the key and MCP proxy Compose services mount the **directory**
read-only as the owner, because the file is written by rename and a file mount would pin the old inode (ADR-0050).
_Avoid_: Keys config, credentials file

### Sessions and turns

**Project**:
A git repository on a server that sessions are created against: a directory directly inside the **Projects root**, addressed by its own name. A project exists only as a directory under the **Projects root**, never as a synthetic picker default. `holosmith project add <url>` clones one there under the name the URL's last segment gives (less a trailing `/` and `.git`), which is the string a create asks for, and `holosmith project list` prints the ones that are there. A project carries its **Project file**, and the app's New-project sheet makes one with `POST /api/projects`. Its machine names are `projects::name_from_url`, `projects::name_is_valid`, `worktree::projects` (the names both the command and `GET /api/projects` answer) and the command `commands::project`.
_Avoid_: Repo, workspace

**Session**:
One unit of agent work: one worktree, one container, one agent process, one id. The id is 16 lowercase hex characters generated by the database, and it is what the branch `agent/<id>`, the container `s_<id>`, `<projects>/.worktrees/<id>` and `<data>/sessions/<id>/` are all built from.
_Avoid_: Task, job, run, conversation

**Session name**:
The deterministic, human-readable name shown for one **session** in the app: derived from the session's 16-hex id (an adjective, a noun and a two-hex suffix, e.g. `brisk-otter-3f`), never stored, and immutable for the session's life. It is the label the app shows, not the session's identity — the id is — and it is never the id or the project's name. It is the primary label in the **sessions screen**'s row, is not drawn on the **session screen**, and is carried in the browser tab title there (ADR-0219).
_Avoid_: Session label, session title, container name, project name

**Create**:
One `POST /api/sessions` request: it validates the body, writes a `starting` row and answers 202 with it. Provisioning happens after the answer, never inside it. A user-initiated create whose provision takes **device fallback** records an unacknowledged **device notice** on the session.
_Avoid_: Start, launch, new session, create session

**Idempotency key**:
The `Idempotency-Key` header a create carries, stored verbatim in the unique column `client_key`: two creates with one key are one session, and the repeat is answered with the same one.
_Avoid_: Client key, request id, dedupe token, idempotency token

**Sessions screen**:
The page the operator works from, at `/`: the **app bar** (the mark, the wordmark and the version this machine runs —
no gear or menu), one **flat list** of sessions, and the bottom bar — whose `New session`
button opens the **new-session sheet**, whose `New project` button opens the **new-project sheet**, and whose `Add MCP`
button is drawn and inert (ADR-0160 D5, ADR-0162). The list is
flat — no group per machine and no counts — so each row shows the **session name** over one mono line carrying
its project tag, the state and the last-active age (the line's `title` is that exact local timestamp), with a mark
and the **delete**'s trash; the machine's name is not drawn (ADR-0219). The mark's colour says nothing
about the state — five colours are handed out by a hash of the session's id, so two sessions are told apart at a
glance — and the state reaches the operator as the word in that line. Rows come from `GET /api/sessions` alone; there
is no other machine to read and no forwarding. Its states arrive as `session.status` frames, so the page holds no
state of its own. Each row carries its session's **delete**: a trash button behind its confirmations in a sheet whose
questions and accessible labels name the session, and an accepted delete leaves the row `deleting`, with
`deletedNotice(name)` — the session's record was kept — under its facts, until the next read (ADR-0133, ADR-0160,
ADR-0182, ADR-0219).
_Avoid_: Dashboard, home page, console, session list page

**New-project sheet**:
The **sessions screen**'s third sheet, opened by the bar's `New project`: a name field with the focus on open, a
`Git URL` field marked `optional` whose sentence says where the project lands (`projects/<name>`, and the typed name
once there is one), and the `Add project` press, at half strength until there is a name. **An empty address is the only
press this page acts on**: it is `POST /api/projects {name}`, which makes the project and commits its **Project file**,
and closes the sheet on the 201 — the name is handed back to the sessions screen, because a project with no sessions is
in the New-session sheet's `<select>` only through `GET /api/projects` (ADR-0189). A name the page can refuse alone is
drawn red beside the field first — a name is one path segment (`projects.rs`'s `name_is_valid`, which the page copies),
so a separator, a space, a name past 255 characters, `.`/`..` or the reserved `.worktrees` — and a name in the
`Git URL` field is answered in the page with `CLONE_NOT_AVAILABLE`, naming `holosmith project add <url>` and the field
to leave empty: a clone is a job and not a request (ADR-0162, ADR-0189). Its words are `copy.ts`'s
(`NEW_PROJECT_TITLE`, `cloneHint`, `CLONE_NOT_AVAILABLE`, `projectNameRefusal`) and its markup is `main.ts`'s
`openProjectSheet`.
_Avoid_: Drawer, project dialog, create-project form

**Session screen**:
The page for one session: the session's **terminal** in a **pane** this machine owns, and the chrome the terminal does
not draw — the **Changes sheet** (closed, it takes no height; open, it unfolds above the terminal) and the **Box** that
says why when there is no terminal behind it (ADR-0145, ADR-0152). While a live terminal is drawn the screen carries
the **terminal bar** with the **Changes sheet**'s icon toggle, the **dictation** microphone and the **live draft**
above it (ADR-0214, ADR-0220, amending ADR-0152's empty-chrome rule); where there is no live terminal the bar is
absent and the **Box** says why, carrying the **Changes sheet**'s button only for a stopped or failed session with a
record to inspect (ADR-0221). It draws **no header**: not the machine's name and its facts, not the **session name**, not the links to the other
screens, and not a back link — the screen is the terminal and fills the page, and the way back to the **sessions
screen** is a drag from the left edge of the screen (`web/src/swipe.ts`, ADR-0153). Where the session has no terminal behind it — `starting`, `stopped`, `error`, `deleting` — the
**Box** says why in a sentence, offers the **resume** where the table has one and (for `stopped` and `error`) the **Changes sheet**'s button, and the recorded screen the route
still serves is drawn under that sentence (ADR-0145). It composes no keystroke and no prompt of its own: there is no
prompt box, steering is typing, and **abort** is Ctrl-C — the three requests it still posts are the **Changes sheet**'s
own actions, plus the **resume** its **Box** offers; a delete is asked for and confirmed on the row, never here. Its path
is `/sessions/<id>` — the one address for a session's terminal — so a reload lands on the same terminal and every
request the screen makes is made against this machine. Its first answer is `GET /api/sessions/:id` and everything
after that arrives on the session's stream; the path is read from the address, not from a router. The page does not
scroll: the pane scrolls its own scrollback and the **Changes sheet** its own body. An unacknowledged **device notice** is
shown once as a modal until acknowledged; the **sessions screen** never shows it.
_Avoid_: Detail page, viewer, session viewer

**Computers screen** (retired):
The retired page that used to list machines at `/computers`: one card per **host registry** row with its name,
origin, **role**, version and **reach**, and the form that registered a machine. It retired with ADR-0160 and the hub
role; there is no host registry, no host route and no host card, and the address falls back to the **sessions
screen**. The counts, the reach and skew sentences and the version comparison went with the screen: `copy.ts` lost
`COMPUTERS_INTRO`, `reachText`, `lastCheckText`, `skewNote`, `forwardingNote`, `hostFailure`, `hostForceOffered` and
`sessionCounts`, and `main.ts` lost `computersSection`.
_Avoid_: Machines page, hosts page, fleet view, nodes

**Update screen**:
Retired with the old browser updater and update API; the **Update sheet** is a bottom sheet, not a screen, and `/update` stays retired.
_Avoid_: Service screen, deploy screen, promote page, release page

**Update sheet**:
The bottom sheet the app bar's **Update** item opens: it shows the **Update report** and **Update log** and offers the press that starts the **Updater**, plus the press that starts an **Update repair session** when the last Update failed or rolled back.
_Avoid_: Update screen, deploy sheet

**Update report**:
The record under `<data_root>/update/report.json` of the latest **Update** attempt: its status, commit, previous commit, start and finish times, and message.
_Avoid_: Deploy report, promotion report

**Update log**:
The output of the latest **Update** under `<data_root>/update/update.log`, truncated at the start of each Update.
_Avoid_: Build log, deploy log

**Update repair session**:
A **Session** created from the **Update sheet** to diagnose and fix one failed or rolled-back **Update**, against the `holosmith` **Project** and starting at the failed commit. It carries a snapshot of the **Update report** and **Update log** in its **Agent directory** and receives an **Update repair message** in its terminal.
_Avoid_: Fix agent, repair agent, update agent (the agent is the **Agent process**; the work unit is a Session)

**Update repair message**:
The opening text automatically inserted and submitted in an **Update repair session**'s terminal, naming the failed commit, status, message and the paths of the copied Update report and log.
_Avoid_: Repair prompt, fix prompt

**Terminal keys** (retired):
The row of keys that used to sit under a session screen's **pane**: Esc, Tab, Ctrl, the four arrows, and the key that
asked the pane for the on-screen keyboard again, drawn only for a session this machine owns because a key wrote into
the pane and a peer's session had none here. The row is gone (ADR-0152): the screen draws no key row under the terminal,
and typing is the phone's or the machine's own keyboard; the later **terminal bar** (ADR-0214) is a dictation control,
not this row. The rules it held — what one key sent, and **sticky Ctrl** —
lived in `web/src/keys.ts`, which went with it.
_Avoid_: Keyboard toolbar, key bar, shortcut bar, soft keyboard

**Sticky Ctrl** (retired):
The retired **terminal keys**' one state: the Ctrl button armed it, and the next keystroke became that keystroke's
control byte — `c`/`C` → `0x03`, which is Ctrl-C and the byte a terminal's line discipline turns into `SIGINT`; `[` →
`ESC`; `?` → `DEL`; any letter → `0x01`–`0x1a`. It was spent by every keystroke, including one with no control form,
which was sent as it was typed rather than swallowed. With the row gone there is nothing to arm it (ADR-0152), so a
control byte is a hardware keyboard's or a phone keyboard's own.
_Avoid_: Ctrl lock, modifier, meta key, chord

**Turn** (retired):
The word pi's own records gave a prompt-to-settled cycle. Holosmith no longer counts turns: the server runs none, emits
no `turn.start` or `turn.end`, and a session's record is the terminal's bytes (ADR-0147). What an operator calls a turn
is what the agent is doing while they watch its screen.
_Avoid_: Request, message, exchange

**Abort**:
Ending what the agent is doing. The operator's path is Ctrl-C in the terminal, one byte the line discipline turns into
`SIGINT` for the program that owns the pty, and no request is made at all. There is no abort route and no ladder: the
container's stop is the machine's own act, through the **stopper** (ADR-0147).
_Avoid_: Cancel, kill, stop

**Turn generation** (retired):
The counter a prompt used to bump as it took a `running` row, so a routine that outlived its turn could tell "the row
is mine" from "somebody else's". Nothing bumps it any more (ADR-0147): the row fact and its machine names
(`sessions.turn_generation`, `TurnGeneration`, `SessionRepository::turn`) stay in the current schema, but no code
produces one any more.
_Avoid_: Turn id, turn number, epoch, attempt

**Turn timeout** (retired):
The deadline a single turn used to have: `turn_timeout_min`, after which the turn was ended through the
**abort ladder** with reason `turn_timeout`. It retired because it lost its subject (ADR-0141): a session's
container runs pi on a **Pty**, nothing says when a program finished a piece of work, and a served session
has no turn for a clock to be per-turn about. What bounds a session that prints nothing is the **idle
stop**'s quiet rule, and `turn_timeout` survives only as a free-form reason word any climb may record — so
`turn::timeout`, `turn::TURN_TIMEOUT` and the key itself are gone, and the word has no machine name at all: it is a
free-form `status_reason` a caller may record, and the notification kind it used to be went with Web Push (ADR-0147).
_Avoid_: Timeout, watchdog, expiry, kill timer

**State**:
One of `starting`, `idle`, `running`, `stopped`, `error`, `deleting`. Its machine names are the `sessions.status` column and the `Status` type. The legal moves between states are the transition table, and no production code changes a state outside the one function that applies a row of it — a create's first state is the table's own `none` row, read rather than spelled again.
_Avoid_: Status code, phase

**Trigger**:
The cause of one state change, one per row of the transition table: `create_accepted`, `pi_ready`, `provisioning_failed`, `prompt`, `agent_settled`, `abort_completed`, `abort_ladder`, `evict`, `idle_stop`, `drain`, `resume`, `unexpected_exit`, `pi_exit`, `delete`, `crash_recovery`, `disk_quota`, `expire`. Its machine name is the `Trigger` type.
_Avoid_: Event, action, cause, command

**Transition**:
One legal state change: a from, a trigger and a to, held as data in the transition table. Its machine name is `Transition`, and the one function that applies one is `Transitioner::apply`, which persists it and then emits its `session.status` event.
_Avoid_: Move, step, change

**Stopped**:
A session whose container is gone but whose history, worktree and events are kept, and which can be resumed. Reached from `idle` by `evict`, `idle_stop`, `drain` and `disk_quota`, from a killed `running` turn by the abort ladder, and from any live state by a **clean exit** — the container's own exit code `0` with no **expected stop** recorded, which is the agent finishing rather than failing; never a dead end, because resume always accepts it. A delete can leave one on its way past: a running turn it had to stop (reason `deleted`) and then would not remove, which is a `stopped` session with nothing wrong with it.
_Avoid_: Ended, closed, paused, evicted

**Expected stop**:
The row's record that a stop of this session's container was the server's own: `sessions.expected_stop`, written by the one stop routine before every `docker stop -t 10` and cleared by a new container's provisioning (and by the exit classification that consumes it). It is what tells an eviction or an idle stop apart from a crash, and it is deliberately **not** part of the session object the API answers. Its machine name is `Stopper`, the one place the flag and the stop live together.
_Avoid_: Planned stop, graceful stop, stop flag, stopping flag

**Fetch class**:
The pinned download a **failed image build** could not reach, when that is what failed: `sessions.status_fetch`, holding
`images::Fetch`'s own word — `pi` for the base recipe's npm install, `cross_toolchain` for the musl fetch — and `NULL`
for every failure the classification does not name, which is every recipe and tree defect. It is written in the same
statement as the state and its reason and cleared by the next state change, and it is one of the session object's keys
because a **create** answers 202 before its image is built: the row is the only place the fact can reach a reader, and
the sentence beside it names the host. A build's answer to the same question is exit 4 (`images::FETCH_UNANSWERED`), and
a create's is the row's class, which `create_failed_ending` in the gate turns into `UNREACHABLE` (ADR-0111, ADR-0176).
_Avoid_: Failure code, error class, fetch error, status code

**Exit classification**:
The decision spec item 6 makes about a container that stopped: with the **expected stop** recorded it was our stop, so the session stays `stopped`; without it, exit code `0` is the agent finishing (`stopped`, reason `pi_exit`) and anything else is a failure (`error`, reason = the last five lines of stderr, which the badge shows as its last line). It is a pure function (`exit::classify`) plus the one entry point that applies its answer (`Exits::record`), which also appends what the container printed to the **session log**. `unexpected_exit` is the failure arm's trigger, `pi_exit` the clean one's. Its observer is the attached stdio: a detached `--rm` container leaves nothing to inspect.
_Avoid_: Exit code, exit status, death, crash detection

**Resume**:
Bringing a stopped (or failed) session back under the same id: the transition table's `resume` row takes it to
`starting`, and provisioning walks it to `idle`. It is a **row action** on the **sessions screen** — `resumeOffered` is
the rule that draws the button in those two states and no other — and it is in the **Box** a **session screen** draws when
the session has no terminal, and the two buttons make one request (`main.ts`'s `postResume`). Since ADR-0154 **entering**
a session's screen is also an action: the screen resumes it once, on this machine only and not while the machine drains
(`autoResumeOnEnter`), retries a transport failure, a `5xx` and an accepted POST whose row settled in `error` or
`stopped` (`resumeRetry`, three POSTs at most, on a 1 s/2 s/4 s ladder whose third rung is never spent), reads the row
after each wait to decide whether the attempt is over, watching or posting again (`resumeAfterWait`), and says what the
machine said in a `<dialog>` when it cannot come back
(`resumeFailure`). Its names in the server are `Trigger::Resume`, `http::sessions::resume` and `room_for_resume` for the
slot it takes. A resume requests the session's full device set again and may take **device fallback**, but records no
**device notice**.
_Avoid_: Restart, reopen, revive, unpause, wake

**Live session**:
A session in `starting`, `idle` or `running` — the only states the cap counts. `stopped`, `error` and `deleting` are not live, so a machine may hold any number of them.
_Avoid_: Active session, running session, open session

**Cap**:
`max_live_sessions`: how many live sessions a machine allows at once, and never fewer than one. A create **and** a resume
at the cap stop the least recently active `idle` session and take its slot, and answer 409 `cap_reached` only when nothing
is idle to stop (ADR-0024, ADR-0154).
_Avoid_: Limit, quota, maximum sessions

**Disk floor**:
`min_free_gb` (default 20, and `0` means **no floor**, ADR-0068): the free space the data root's filesystem must
have before a machine starts work. One measurement — `df -Pk`, its `Available` column in `disk::available_gb`,
the comparison in `disk::verdict` — is read by three places: the controller's **preflight**, which refuses the boot;
`doctor --quick`, which prints the same finding; and the two request paths that *start* work,
`POST /api/sessions` and `POST /api/sessions/{id}/resume`, which answer `507 disk_floor` below it with a
sentence naming both numbers and the fix. Only a run that provisions containers is measured at all
(`disk::guarded`: the Docker backend; a stub run is not guarded) — so on a stub run `doctor` still reports the `disk`
line and the request paths do not ask, which is the same split as a stub controller booting on a full disk — and `0` means
*nothing is measured*, not "measured and passed", so a floor of `0` needs no `df`. The refusal is asked before
the project's refusals and before the cap, and only starts are refused: nothing on a running turn's path reads
the disk. Its machine names are `disk::{measure, available_gb, verdict, guarded}`, `http::disk::refusal`,
`DISK_FLOOR` and `ApiError::disk_floor`.
_Avoid_: Disk quota, storage limit, free-space check (a **disk floor** is the machine's; a **session disk cap**
is one session's)

**Session disk cap**:
`session_disk_soft_gb` (default 40, and `0` means **off**): how large one session's disk may grow before the
machine stops it, so one bad build cannot starve the others. The cap counts the session's worktree plus its inner
Docker storage (`<data>/sessions/<id>/docker`, counted only when that directory exists). A **watchdog**
(`quota::Quota`, spawned by the controller beside the **sweeper**) measures each idle session's worktree locally
with `du -sk` and its inner Docker storage through the **broker**'s trusted read-only helper (ADR-0205), sums the
two measurements on a five-minute tick — the interval is a constant, because it *is* the policy — and
when the size is over the cap it moves the row to `stopped` (never `error`), stops the container through the
**expected stop**, and writes one `error` event with `code: "disk_quota"`, the measured size and the cap. The stop
is **resumable after cleanup**: nothing is deleted, and the operator raises the cap for a large Rust project rather
than fighting it, because `target/` and `node_modules/` are inside the worktree and therefore counted, and a Sysbox
session's layers, images and volumes are inside its Docker directory. A session's built inner Docker storage is
kept until the session is deleted, when the broker's trusted helper removes it (ADR-0195, ADR-0197, ADR-0205, ADR-0206); no
gate or watchdog deletes it. A session's writable caches are its own (decision D2, spec item 14): the only mounts it
shares are the project's `.git` and the read-only **machine build cache**, so a first build is slow unless that cache
already carries the layers. The machine build cache is host-owned and outside this cap. **Amended by ADR-0107:** one Rust
session's full test run and both musl release builds measured 9.6 GB of `target/`, so the shipped default became
20 — and a cap that exempted a build tree would not be the watchdog it exists to be. **Amended by ADR-0206:** the
shipped default is 40, because the cap also counts a Sysbox session's inner Docker storage and a BuildKit Sysbox
full-gate session measured 9.39 GiB of worktree plus 15.90 GiB of inner Docker storage, 25.29 GiB together.
Its machine names are `quota::{Quota, WorktreeUsage, DISK_QUOTA, watchable, measure, over}`, the broker's
`Operation::MeasureSessionStorage`, `Outcome::StorageSize` and `measure_run_args`, the trigger
`Trigger::DiskQuota`, the event kind `events::ERROR` and the reason `DISK_QUOTA`.
_Avoid_: Disk quota (the code's word, not the concept), storage limit, per-session filesystem, hard cap

**Evict**:
Stopping the least recently active `idle` session so a create or a **resume** can take its slot: the row becomes `stopped` with reason `evicted` and the container is stopped, while history, worktree and events stay. "Least recently active" is `last_active_at`, and a `starting` or `running` session is never a candidate — it is live and its turn is nobody's to end. Its machine names are `Trigger::Evict`, `SessionRepository::oldest_idle`, `http::sessions::evict_one` and the reason `EVICTED`.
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
endpoint — nothing a client sends starts it — and a process has one, spawned by the controller unless the key is
`0`. Its machine names are `Sweeper`, `Sweeper::sweep` (one pass, which a test awaits) and `sweeper::quiet`.
_Avoid_: Reaper, janitor, cron, garbage collector

**Startup reconcile**:
The pass the controller makes before the listener answers anything, putting right what a `kill -9` left behind: every
row that was live when the process died (`starting`, `idle`, `running`) is moved to `starting` through the
table's `crash_recovery` row and provisioned again — a row whose turn was in flight carries the reason
**`interrupted`**, so it comes back `idle · interrupted` — and every name no row owns is removed (a leftover
container unless its row is a delete in progress, an `agents_*` network, a `.worktrees/<id>` directory and a
`<data>/sessions/<id>` directory only when no row has the id, and a **WIP ref** whose id no row names). It never deletes
a branch — that is the work — and it never finishes a `deleting` row's teardown.
A second pass leaves the same names and the same rows; it restarts the live sessions again, which is what a
reconcile is. Its machine names are `Reconciler`, `Reconciler::run`, the reason `INTERRUPTED` and the trigger
`Trigger::CrashRecovery`.
_Avoid_: Recovery job, crash handler, cleanup, janitor

**Stopped-session expiry**:
The daily policy that removes a session nobody came back to, so the operator does not prune by hand: a row
`stopped` for longer than `stopped_ttl_days` (default 7) is handed to the **Delete flow**, which takes every name
the session had and keeps only its **Session record** — which is why an expiry is a delete and never a purge, and why
it asks nobody: there is nobody to ask. An `error` row is never a candidate, and neither is one already `deleting`. It is item 15's `stopped_at` clock that decides, and no screen counts the days down
any more: the retention countdown left the row with the four-line row, and the **Sessions screen** says a deleted row
was kept instead (ADR-0160, ADR-0133). Its machine names are
`expiry::Expiry` (and `Expiry::sweep`, one pass a test awaits), `expiry::TICK`, `expiry::cutoff`,
`Trigger::Expire`, `SessionRepository::expired_before` and `sessions::complete_deletion` (the **Delete flow**'s
second half, which the operator's `DELETE` runs too).
_Avoid_: Prune, reap, garbage collection, cron, auto-cleanup

**Delete flow**:
The one way a session is removed, and the only thing here that destroys work. `DELETE /api/sessions/:id` reads the
row, moves it to `deleting` and answers 202; a background task then revokes the session's key, writes the **Session
record** into the **Archive**, removes what the backend owns — the container, its network, the worktree and its
registration, the branch, the **WIP ref** and the session directory — and removes the row, its event log and its
recorded terminal chunks. **It is never refused**: no query, no flag, no `409`, and no pre-check that could fail, so a
worktree that is not there, a worktree that is dirty and a repository git cannot read all end with the row gone and the
fact in the log. What the operator gets instead is the **Delete sheet**'s two dialogs. Repeating the request while the
row exists re-runs the removal; once the row is gone the answer is 404. It has two **halves and two callers**: the
request half (`sessions::deletion`) reads the row and answers a `deleting` one by re-running the removal, and the second
half (`sessions::complete_deletion`) is the transition and the spawned task. A `DELETE` is not its only entry — a
**Stopped-session expiry** runs the same second half with `Trigger::Expire`, which is what "using the delete flow"
means, and a **Merge** is no longer one at all (ADR-0182).
Its machine names are `Deleter` (and the task's `Deleter::remove`), `Trigger::Delete` and the state `deleting`.
_Avoid_: Purge, drop, cleanup, destruction

**Session record**:
What a **Delete flow** keeps, and the only thing it keeps: `<data>/archive/<project>/<UTC timestamp>-<session id>/`
holding `session.log` (the launch line and the exit tail) and `transcript/<pi's session>.jsonl`, flattened out of
`pi-home/sessions/**`. Ten per project, oldest pruned after every write, and `doctor` names the directory and its size
once. It is an allow-list and not a copy of `pi-home`: `auth.json`, `models.json`, `models-store.json` and `mcp.json`
carry the session's dummy key and are never copied. **It is not a backup**: nothing in it can restore a worktree, the
delete never reads it, and it exists for later analysis rather than recovery. A failed write is one `warn` and the
delete proceeds. Its machine names are `archive::write`, `archive::KEEP`, `archive::root` and `Check::Archive`.
_Avoid_: Kept work, backup, snapshot, dump, recovery point

**Delete sheet**:
The app's two dialogs in front of that request (ADR-0182). The first names the session and says the stop, the
container, the worktree and the uncommitted work in it all go, and that it cannot be undone. Pressing *Delete session*
reads `GET /api/sessions/{id}/commits` with both buttons disabled, and only `unmerged` > 0 opens the second: "<name>
has N commits that are not on main or master. Deleting the session deletes them too. This can't be undone." — with the
session's name leading (`commitsQuestion(name, commits)`), and one commit takes the singular throughout, "<name> has 1
commit that is not on main or master … deletes it too". **Unmerged** is
the session's own commits no existing local `main` or `master` holds, so a branch whose work already landed in a target
is **Ahead** of its base and still draws no second dialog; a repository with neither branch falls back to the ahead
count and warns. Ancestry is strict (a squash merge or cherry-pick still warns) and nothing is fetched. There is
no confirmation for a dirty worktree — the first sentence says it — and none at all on a path with nobody to ask (the
**Stopped-session expiry**). The race between the read and the press is accepted. Its rules are `web/src/copy.ts`'s
`deleteQuestion`, `commitsQuestion`, `COMMITS_TITLE` and `DELETE_COMMITS_LABEL`, and its DOM is `main.ts`'s
`openDeleteSheet`, `confirmDelete`, `openCommitsSheet` and `sendDelete`.
_Avoid_: Force delete, delete confirmation, purge dialog

**Kept work**:
Retired, and the word is here so it is not rebuilt (ADR-0182). A delete used to leave branch `agent/<id>` in the
repository when it had commits beyond its base and no target held them, and `refs/holosmith/wip/<id>` when its tree
differed from the branch's, and the 202 named them under `kept` with a `git branch rescue` command. **Nothing a delete
keeps is in the repository any more**: the branch, the ref and every other name go, and the one thing kept is the
**Session record**, which restores nothing. The keep-rule's machine names — `worktree::Retained`, `Worktree::retained`,
`keeps_branch`, `recovery` and the `landed` parameter — are gone with it.
_Avoid_: Preserved work, residue, leftovers, orphan branch, recovery

**Unsaved work**:
Retired with the refusal it named (ADR-0182). A delete used to answer `409 unsaved_work` when the session's uncommitted
work could not be snapshotted, and `?force=true` was the operator saying the work could go anyway. There is no such
answer, no such query and no such button: a delete is never refused, and the worktree's uncommitted work is named in the
**Delete sheet**'s first sentence instead.
_Avoid_: Dirty worktree (that is the **Merge**'s refusal), lost changes, uncommitted state

**Drain**:
Refusing new work and waiting for running turns to finish, so the machine can restart. `holosmith drain [--wait 10m]`
asks for one over the **admin socket** and is answered with one word — `drained`, `expired` or `refused` — which is
the exit code (0 only for `drained`). It is the process's, not the database's: `draining` is a bit the restart
clears, so there is nothing to un-drain. Its wait is the `running` rows, its stop is every `idle` row with reason
`server_restart` through **expected stop**, and it is **not** a shutdown — the controller keeps answering reads, and
`SIGTERM` is still what ends the process.
_Avoid_: Shutdown, quiesce, pause

**Provisioner**:
The background work that turns an accepted session into a running one, reporting progress by step.
_Avoid_: Launcher, bootstrapper

**Companion**:
One project-defined container declared in a project's **Project file** under `[[companion]]`: a unique `name`, a
`dockerfile` path confined to the project, and optional logical `runtime` and `devices`. Every declared companion starts
with every session of that project, joined to `agents_<id>` with its name as the network alias; a start failure —
including a device attachment failure — refuses the create and rolls the partial resources back (**device fallback**
does not apply to companions), and stop/delete/resume carry the companions with the session, as does
a natural agent exit (the companions stop). Its image is `hs-<project>-<name>:<digest>` built under the same
machine/per-image locks and `<data>/images` log as a project image; the digest is the SHA-256 of the length-prefixed
repository name (`hs-<project>-<name>`), the length-prefixed recipe bytes and the base image's tag. There are no
free-form Docker arguments; the broker validates and composes every flag from the machine runtime catalogue and the project's device bindings. The fixed
**dictation service** is not a companion: it belongs to the machine and runs once, not per session or per project.
_Avoid_: Sidecar (alone — say **Companion**), service, plugin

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
_Avoid_: Provider, driver, engine, runtime (for a Docker runtime say **container runtime**)

**Container runtime**:
What Docker runs a container under: the **host runtime** `runc` by default, or a daemon-installed one such as
`sysbox-runc`. A **Project file** names only a **logical runtime** (`RuntimeName`); the machine's `[runtimes]` table is
its runtime catalogue (`RuntimeCatalog`), mapping each logical name to a host runtime (`RuntimeRef { logical, host }`).
The broker validates the mapping against the daemon's runtime list and passes `--runtime <host-runtime>`, omitting the
flag for the default. `doctor --quick` prints a configured mapping and reports a missing or unavailable one as `info`
(it must not refuse a boot); `doctor --full` reports the same problem as `fail` (ADR-0193). This is distinct
from `runtime::Backend`, which chooses the stub or Docker backend for a run, and from `Runtime`, a run's backend and
start instant.
_Avoid_: Runtime (alone — say **logical runtime** or **host runtime**), runtime engine, Docker backend

**Device catalogue**:
A project's `[devices]` table in its **Project file**, a `DeviceCatalog` mapping each **logical device** (`DeviceName`)
to an approved **DeviceBinding**: an absolute host `path`, an optional `gid` added as `--group-add`, and an optional
`projects` allow-list. The project's `[session] devices` and a companion's `devices` select logical names from that
table; the broker resolves each for the project against the container's view of the host filesystem (host `/dev` mounted
read-only) to a `ResolvedDevice`, passes `--device <path>:<path>`, and refuses an unknown or restricted device. An
absent device triggers **device fallback** for a session; a companion's devices still refuse. A device is attached at
create, so a hotplugged one needs a **resume** or recreate. `doctor --quick` prints the bindings
and requests and reports a problem as `info`; `doctor --full` reports it as `fail` (ADR-0193, ADR-0216, ADR-0218,
ADR-0225).
_Avoid_: Device list, device config, host device path (when a logical device name is meant), catalogue (alone — say
**runtime catalogue** or **device catalogue**)

**Device fallback**:
The provision-time rule that a session starts without any of its requested devices when attaching them fails
operationally, rather than refusing the session; a device selection error still refuses it. It applies on every
provision and is all-or-nothing: one attempt with the full requested set, and a failure drops every requested device
(ADR-0225).
_Avoid_: Partial attach, best-effort devices, device retry

**Device notice**:
The one-shot warning on a new session created through **device fallback**, naming the omitted logical devices in
requested order until acknowledged; it is not raised by a **resume**, startup recovery or update repair and clears on
session error (ADR-0225).
_Avoid_: Device error, device toast, warning banner

**Stub backend**:
A session backend that performs the lifecycle without Docker, git or a real agent: a provisioning step is a delay and a
note, and each of a session's stand-in terminals draws for a pane (ADR-0001, ADR-0138). It produces no events — the
transitioner's `session.status` is the only frame a create emits.
_Avoid_: Mock, test mode, dry run

**Fake pi**:
`holosmith container fake-pi`, a stand-in agent program for tests: it draws one line on its terminal and answers the
**pinned pi version** to `--version`, so the launch line, the terminal and `agent::version_check` are exercised without
a provider. Its machine names are `fake_pi::draw_on_terminal` and `fake_pi::TERMINAL_FLAG`; the RPC replay it used to
speak retired with the **record mapping** (ADR-0147). It is not the **stub backend**: the stub is in-process and
provisions nothing (ADR-0001), while this is a process inside a container that the backend really launches.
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
`PI_CODING_AGENT_DIR` names it. It is a **mount** of the session's container, at its own host path. pi's own part is
seeded once and only where it is missing — `settings.json`, the session's model and thinking level and no secrets — and
this build writes `models.json` (the session's **Dummy key**), `mcp.json` (the **MCP server (the session's)**, taken
away when `[linear] mcp` is `off`), `gitconfig`, `AGENTS.md`, `APPEND_SYSTEM.md` and the **Delegation extension**'s
`extensions/subagent/config.json`, plus the mount targets under `resources/` for the machine's **Host resources**. A
resume therefore re-renders those files and leaves pi's own files where pi wrote them — the session file among them
being what a resume continues (ADR-0185).
_Avoid_: Pi home, config dir, profile

**Host resource**:
One host directory the machine's `[agent]` config lists as a Pi resource source — `skill_dirs` or `prompt_dirs` —
mounted read-write into every session (read-only into a Retrospective) at
`<pi-home>/resources/<kind>/<index>` and passed to Pi with `--skill` or `--prompt-template`. Editing files inside it
needs no rebuild; changing the list needs a controller restart (ADR-0215).
_Avoid_: Built-in skill, embedded prompt, prompt directory, Pi mount, image resource

**Skill source**:
One entry of `[agent] skill_dirs`: a host directory Pi loads as a skill tree with `--skill`, mounted read-write in a
session so an agent can add a skill and read-only in a Retrospective.
_Avoid_: Skills directory, skill mount, built-in skill

**Prompt-template source**:
One entry of `[agent] prompt_dirs`: a host directory Pi loads as prompt templates with `--prompt-template`, mounted
read-write in a session and read-only in a Retrospective.
_Avoid_: Prompt, prompt directory, slash command

**Delegation extension**:
`pi-subagents`, the package that lets a session's agent hand part of a ticket to child agents. It is the **base
image**'s, at the version `compose.yaml`'s `x-build-args` pins under `HOLOSMITH_SUBAGENTS_VERSION`, and a session gets
it from the image and from nowhere else: `agent::SUBAGENTS` is the global tree it is installed into, the image is asked
once whether it holds that directory (`(pi <version>, subagents present|absent)` on the launch line), and only a yes
adds the two words to it — because pi given `-e` for a path that is not there prints one error and exits instead of
starting. Nothing is read from the pi directory of the host account, and there is no per-session choice about it. Its
own configuration is the one file in the **Agent directory** that is not pi's: `extensions/subagent/config.json`,
`[agent]`'s two deadlines plus the compact-result keys (`artifactDir: session`, `inlineToolDisplay: summary`,
`activeRunsPrompt: true`) rendered on every start and inert on an image that carries no extension. Its machine names
are `agent::SUBAGENTS`, `agent::SUBAGENT_CONFIG` and `images::SUBAGENTS_ARG`.
_Avoid_: Subagent extension, plugin, delegation package

**Box**:
The rectangle a **session screen** draws for a session's terminal, `div.terminal-pane`: the head a state's sentence and
its action are drawn in (`.box-head`), and the screen the emulator draws in (`.box-screen`) under it (ADR-0145). A box
with no screen is the height of what it says, which is how `starting`, `deleting` and a session this machine has no pane
for are drawn. It is not the glossary's **Pane**, which is one browser's connection to a session's terminal: the box is
the rectangle on the screen that shows what that connection draws, or says why there is none. Its browser names are
`main.ts`'s `drawBox`, which fills it from the state's rule and tells the **terminal bar** whether a live terminal is
drawn (`dictation.setLive`), and `showScreen`, which is its one writer for whether it has a screen.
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
then closed. **The page keeps the emulator across a connection, not the connection** (ADR-0180): a session with an
attached pane is never idle-stopped, so the socket goes and the screen stays, and the next connection asks for what
came after the last seq the pane has drawn — its **mark** — instead of for the record's first chunk. A page that holds
no emulator, which is every page load, still replays from there. That is scoped by the launch: a pane is
answered while this process holds one, so a session a restart forgot — an `error` row, which the
reconcile leaves alone — keeps its recording and answers `409 no_terminal` until a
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
message is one of the channel's two frames, one per direction: a pane's **grid** upward as `{"cols": …, "rows": …}`
(ADR-0139), and a **mark** downward as `{"seq": n}`, naming the seq the bytes before it carried (ADR-0180). A text
message *up* that is not the grid is refused with one sentence and a close, because a frame must not be guessed out of
a stream of keystrokes; a text message down that is not a seq is ignored, because it names bytes the page already has
and a seq invented out of it would be a screen quietly missing bytes. Its handshake is checked once, by Origin, because
a WebSocket is not protected by CORS and a browser cannot put the client header on one; the bytes after it are not
re-checked. Its inbound bound is one name, and a pane that falls behind the terminal's bounded fan-out is closed with a
reason naming the loss rather than given a gap.
_Avoid_: Terminal stream (that is the **stream**'s word, and it is SSE), pty channel, socket protocol

**Mark**:
The highest seq of a session's **recording** a **pane** has *drawn*, which is the only point a connection may resume
from, and it goes up the channel's own query: `GET /api/sessions/{id}/terminal?since=<mark>` reads the record from
there, so a screen the page has kept is not repainted from the session's first chunk (ADR-0180). It is a seq and never
a count of bytes, `null` before the pane has drawn anything — which is the whole record — and it moves only when the
emulator's own write callback fires, because "handed over" is not "drawn": a mark naming queued bytes would make the
next replay skip them. Its machine names are `http::terminal::resume_point`, `web/src/terminal.ts`'s `mark` and the
`{"seq": n}` frame.
_Avoid_: Offset, cursor position, scroll position, `since` as a time (it is a seq, and there is no clock in it)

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
`crates/holosmith-controller/schema.sql` and `sessions.last_chunk_seq`.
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

### Dictation

**Dictation**:
Hold-to-talk speech input for one session's terminal: while the microphone button in the **terminal bar** is held, the
browser records speech, and releasing inserts the sanitized transcript once as typed bytes. A second hold on the same
machine is refused while one is open.
_Avoid_: Voice input, speech mode, prompt, transcription, voice command

**Dictation service**:
The fixed, machine-wide Compose service that holds the operator-provided speech model and turns recorded speech into
text for the controller. It is not a session proxy, not a **Companion**, and no session container or session network
can reach it; its model is a file under the data root, not a config key or part of an image.
_Avoid_: Speech proxy, transcription server, speech-to-text sidecar, companion, Whisper service

**Terminal bar**:
The persistent strip at the bottom of a **session screen**'s visible area that holds the **Changes sheet**'s 48 px
round icon toggle immediately left of the **dictation** microphone button; it is the one control row under the
terminal and sits above the on-screen keyboard or safe area (ADR-0214, ADR-0220, amending ADR-0152 without restoring
the retired key row). It is shown only while a live terminal exists; where there is no live terminal the **Box**
carries the **Changes sheet**'s trigger.
_Avoid_: Key row, keyboard toolbar, shortcut bar, command bar, bottom menu

**Live draft**:
The non-interactive bubble immediately above the **terminal bar** that shows the latest lines of the current
**dictation**'s accumulated partial text while the microphone is held. It never enters the terminal, is discarded on
release or cancellation, and is not history or a transcript.
_Avoid_: Preview, caption, transcript, ghost text, suggestion

### Events and history

**Event**:
One durable record in a session's stream, identified by a strictly increasing seq. Stored in the `events` table and written only by the event writer.
_Avoid_: Log line, message, item

**Seq**:
The per-session sequence number of an event, assigned by the event writer from the session's `last_seq` counter and never reused, and **not** dense: a row can go (a delete removes a log, and an older release's compaction replaced rows), so a gap is legal and the next seq is `last_seq + 1`, never `MAX(seq) + 1`.
_Avoid_: Offset, id, index

**Message snapshot** (retired):
One event that replaced the deltas of an old message with its whole state — the fold compaction wrote, and the one place a seq was reused (it took the highest seq among the rows it removed). It retired with the message kinds (ADR-0147) and so did compaction; the word survives only in the `_Avoid_` lines that keep "snapshot" for the one thing that still owns it, a database snapshot.
_Avoid_: Snapshot, rollup, summary

**Session log**:
`<data>/sessions/<id>/session.log`: the append-only file that holds the server's own **launch line** and then what the
container's process printed — the terminal's bytes, kept as a bounded tail (`agent::TERMINAL_TAIL`, drained from the
pipe but not stored whole) with escape sequences and redraws and all, because that is the stream — followed by
`docker run`'s own stderr (`agent::ERRORS_TAIL`): the CLI's sentences and the helper's refusals, which is all a launch
that never reached the container has to say. No timestamps. It is the complete record, where the row's `status_reason`
keeps only `exit::REASON_LINES` of what the terminal *showed* of a failure. Its machine names are `exit::LOG_FILE` and
`exit::session_dir`. A row draws none of this file, and no longer draws a reason either: the state is one word in the
row's one line, and a reason that is a sentence — an `error`'s tail, a stop's notice — is the session screen's box,
drawn whole in the machine's own lines (`copy.ts`'s `paneText`, ADR-0145). An operator reads it at
`<data>/sessions/<id>/session.log`; there is no CLI verb that tails it.
_Avoid_: Container log, pi log, stderr log, transcript

**Event writer**:
The one thread that assigns each event's seq, commits a batch of events in one transaction, and only then broadcasts it. Its two handles are `EventWriter` (a producer appends) and `EventStream` (a subscriber reads committed events).
_Avoid_: Logger, event loop, queue

**Stream**:
The HTTP response at `GET /api/sessions/:id/events`: one session's committed events as server-sent events, replayed from the client's last-seen seq and then delivered live. Its SSE `id` field is the seq. Not the `EventStream` handle, which is the in-process subscriber the event writer broadcasts to.
_Avoid_: Event stream, connection, feed, socket

**Last-Event-ID**:
The request header a reconnecting client sends: the last SSE `id` it received, which is a seq. The replay starts at that seq plus one; absent or unusable, it starts at the beginning of the log, which a session's whole record fits. It is the **stream**'s resume point and not a **pane**'s: this one is a header the browser puts on the SSE request, while a pane names its **mark** in the **terminal channel**'s own query, `?since=<mark>` (ADR-0180) — two resume points, two mechanisms, and neither is the other's spelling.
_Avoid_: Cursor, offset, resume token, since (that word is the pane's query, and this header is the stream's)

**Stream registry**:
The per-session record of open streams that `AppState` carries: how many are open, one close signal each, and — for a
session's **panes** — the **grid** each has reported, whose per-dimension minimum is the session's. Its machine names
are `events::StreamRegistry` and `events::StreamGuard`, with `count`, `report` and `grids` as the reads.
_Avoid_: Subscriber list, presence, connection pool

**Keep-alive comment**:
The `:` line axum's keep-alive writes on a stream that has been silent for 15 s, so an intermediary cannot idle-close it. Its machine name is `KEEP_ALIVE_INTERVAL`, re-exported from `http`; nothing writes it by hand.
_Avoid_: Heartbeat, ping, keepalive event

**Coalescing** (retired):
Merging the consecutive deltas of one message and kind inside one event-writer commit into a single row with one seq.
It had one kind to merge — `message.delta` — and that kind retired with the transcript (ADR-0147), so the writer
commits the batch it collected and reads no payload. The 25 ms commit window stays: it is a latency ceiling on a
transaction, not a merge rule.
_Avoid_: Batching, debounce, dedupe, aggregation

**Usage**:
The token counts pi reports for a message, and **not** a number Holosmith prints. Those counts are pi's own and the
operator reads them inside the terminal, where pi draws them; what retired is Holosmith's copy — `message.end`'s
`{"usage": {"in", "out"}}` key, the session screen's `in N · out N` line and its "no usage reported" sentence, and
the event writer's addition of each message's counts to a session total (ADR-0042, ADR-0146). The two columns
`usage_in` and `usage_out` remain in the current schema's `sessions` table and still in the row's body: they hold what
an earlier release recorded, and **nothing adds to them any more**, so a session created now reads `0` for ever and an
older one keeps the number it stopped at.
_Avoid_: Cost, tokens, billing, price, spend

**Token budget** (retired):
The ceiling `max_session_tokens` used to put on what a session had spent, ended through the **abort ladder** with reason
`budget_exceeded` when the tally reached it. It retired because it lost its tally (ADR-0146): the counts came on
`message.end`, the records retired with the transcript, and a session's messages have nothing to add to the columns
any more — so a configured bound could never fire, and leaving the key in the config is the failure mode ADR-0135's D5 and
D7 named. What bounds a session that prints nothing is the **idle stop**'s quiet rule
(ADR-0141). The key, `Turn::over_budget` and the runner's poll are gone; the reason word survives as a free-form
`status_reason` a caller may record, with no machine name of its own: the notification kind it used to be went with Web
Push (ADR-0147).
_Avoid_: Limit, quota, cap (the cap is `max_live_sessions`), ceiling

**Record** (retired):
The word was pi's RPC unit: one JSON object printed on its stdout in RPC mode, framed by a lone LF (`docs/rpc.md`) — a
`response` to a command, a session event, an extension UI request, or the process's own bookkeeping — which was at most
one frame and never an **event** itself. It retired with the channel that carried it (ADR-0137): the container's main
process is the **pty** helper and its stdout is the terminal's bytes. The recordings of five real turns, and the
**mapping** that replayed them, went too (ADR-0147), so nothing in this build reads or writes a record.
_Avoid_: Line, message, frame, event

**Transcript** (retired):
The session screen's folded rendering of the agent's output — one block per message id, with a marker per turn boundary.
It was the screen's subject for most of this build's life and stopped being it when the screen became a **VT emulator**
(ADR-0135, ADR-0147): a session's transcript is now its **terminal**'s recorded byte stream (**Chunk**, **Replay**), and
the word survives only in that sense. Its machine names — the model in `web/src/transcript.ts`, the frames it folded and
the routes that carried them — are deleted, and the app's own sentences, labels and paths moved to `web/src/copy.ts`.
_Avoid_: Log view, output, console, chat

### Work and results

**Worktree**:
The git worktree that holds a session's files, on its own branch: `<projects>/.worktrees/<id>`, on branch `agent/<id>`, made from the project repository's `HEAD`. Its machine name is `Worktree` in `crates/holosmith-controller/src/git/worktree.rs`, which is also where the creating, counting and removing live.
_Avoid_: Checkout, copy, clone

**Start lock**:
The per-session mutex a container start holds, so two starts of one session cannot interleave `rm -f` with `run` and make one of them fail with "the name is already in use". It is `DockerBackend`'s, and it is `tokio`'s because it is held across an `await`.
_Avoid_: Create lock, session mutex, start guard

**Session container**:
The container one session runs in: the name `s_<id>`, the image its project resolves to (a **project image**, or `base_image` when the project carries no recipe), and the mounts the session needs. Its machine name is `SessionContainer` in `crates/holosmith-controller/src/container.rs`.
_Avoid_: Agent container, sandbox, box (not for a container: the rectangle on a session's screen is the **Box**)

**Session shape**:
The lifecycle, hardening, limits and identity a container has because it is a session's: `-i --rm --init`, `--cap-drop ALL` with `--security-opt no-new-privileges` and `--workdir /work`, the three `container_*` limits, and `--user` as the data root's owner. Its machine name is `SessionShape` in `crates/holosmith-controller/src/container.rs`, consumed by `SessionContainer::run_args` and by `ImageRun::run_args`, so a second spelling of one of those flags is a second place to forget it.
_Avoid_: Flags, options, container settings (that is `ContainerSettings`)

**Mounts**:
The four bind mounts of spec item 1 that make a session's files reachable: the worktree at `/work` (writable), the project repository's `.git` at its own host path (writable, because `objects`, `refs`, `logs` and `worktrees/<id>` are what a commit writes), and `.git/hooks` and `.git/config` stacked on top of it **read-only**, because each is a way a repository could run a program on the host. Each keeps its host path inside the container except `/work`, because a worktree's `.git` file holds an absolute `gitdir:`. Its machine name is `Mounts` in `crates/holosmith-controller/src/container.rs`.
_Avoid_: Volumes, binds, mounts list

**Refused project**:
A project the machine will not start a session for, answered by the create (and by a resume) with one sentence and one of five codes: `git_not_directory` (a `.git` that is not a directory, or no checkout at all), `submodules_present` (`.gitmodules` or `.git/modules`), `worktree_config_enabled` (`extensions.worktreeConfig`), `unusable_image` (the recipe its **Project file** names is not a regular file, is empty, cannot be read, or a project name Docker cannot spell as a repository — the sentence names the path), and `project_file` (that file cannot be read, names a key this build does not have, or names a path outside the project — the sentence is the file's own, `path:line:col: key: message`). Its machine name is `Refusal`, answered by `worktree::refuse` and by `projectimage::resolve` for the image, asked through `Backends::refuse`; nothing is written for it, and a stub run refuses nothing because it mounts no repository. A project with **no** recipe is not refused: it runs `base_image`.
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

**Unmerged**:
The number of a session branch's own commits no existing local `main` or `master` holds: the minimum across the two of
`git rev-list --count refs/heads/agent/<id> --not refs/heads/<target> <base_commit>`. It is what the **Delete sheet**'s
second dialog counts, and it is **not** the configured `[merge] targets`: the delete's check assumes the two conventional
mainline names, and a repository with neither falls back to **Ahead**. Ancestry is strict (a squash merge or a
cherry-pick writes new ids and still counts) and nothing is fetched. `GET /api/sessions/{id}/commits` answers it beside
`ahead`, which is unchanged.
_Avoid_: Behind (that is a **Target branch**'s commits), landed (a landing with the same ids is `unmerged` 0; a rewritten
one still counts)

**Behind**:
The number of commits a **target branch** has that a session branch does not: `git rev-list --count agent/<id>..<target>`. The other half of **Ahead**, and computed rather than stored. It is `null` (not `0`) when the repository has no target, because there is then no branch to be behind.
_Avoid_: Lag, drift, gap

**Target branch**:
The branch a session's work is merged into: the first **existing** branch of the configured `[merge] targets`, in that order (default `main`, then `master`), which is the one the UI preselects. A name the repository does not have is not a target — for the read *and* for the merge (`422 bad_target`), which are one rule rather than two. A **Merge** may write only a branch in that list, and where it writes it depends on which checkout holds it (see **Fast-forward**).
_Avoid_: Main, trunk, destination

**WIP snapshot**:
Retired (ADR-0182). It was a commit of a session's uncommitted work at `refs/holosmith/wip/<id>`, written through a
temporary index so the branch, the working tree and the session's own index were never touched, and taken after a turn,
before a stop and before a delete. `snapshot::take`, `SessionBackend::snapshot`, `holosmith container snapshot`, `409
unsaved_work` and the keep-rule that read the ref are all gone. What survives is the **WIP ref** a previous release
wrote, which a delete removes and the startup sweep removes when its row is gone.
_Avoid_: Stash, backup, autosave, checkpoint

**WIP ref**:
`refs/holosmith/wip/<id>`, the name a **WIP snapshot** used to write and this build only removes. A delete takes it with
every other name the session had (`Worktree::remove`), and the startup **Reconcile** takes one whose id no row names
(`worktree::wip_ids`, `worktree::drop_wip`). Nothing writes one any more. Its machine names are `worktree::WIP_PREFIX`,
`worktree::wip_ids` and `worktree::drop_wip`.
_Avoid_: Snapshot ref, stash ref, backup ref

**Commit author**:
The `user.name`/`user.email` pair git stamps on a commit, and the one value this build gives a session: `holosmith <holosmith@localhost>`, the same constant a **Merge** carries. It reaches the **Session container** as `<data>/sessions/<id>/pi-home/gitconfig`, written on every start and named by `GIT_CONFIG_GLOBAL` — two non-secret strings that appear in `git log` anyway, which is why this is not the credential the mount and environment rules forbid. Every commit in a session carries it, so the history is coherent but says nothing about who drove it. Its machine names are `container::{IDENTITY, git_config, GIT_CONFIG_FILE, GIT_CONFIG_ENV}` and `DockerBackend`'s `write_git_config`.
_Avoid_: Identity (that is the **Machine**'s, and an unreadable one is a refusal), committer, signature (that is `commit.gpgsign`)

**Project backup**:
One git bundle of a project repository — every branch and tag, `--all` — taken at most once per calendar day (UTC) when `project_backup` is on: `<data>/backups/<project>-<YYYY-MM-DD>.bundle`. It is written aside, verified with `git bundle verify`, then renamed into place, and the last seven days per project are kept; the create takes it before the session can touch the repository, and a failure is a log line that does not block the session. Its machine names are `backup::Backups` and `Backups::take`.
_Avoid_: Snapshot (that is the database snapshot), archive, dump, checkpoint

**DB backup**:
Retired. There is no scheduled database backup and nothing takes one automatically: a machine's database has no
recovery point. Take one by hand — `sqlite3 /var/lib/holosmith/data/app.db "VACUUM INTO '<somewhere>/app.db'"` — on a
stopped machine.
_Avoid_: Snapshot (that is the database snapshot)

**Changes view**:
The answer to `GET /api/sessions/{id}/changes`: what a session's branch changed against its **base commit** and whether it would merge into its **target branch**. Eleven keys — `branch`, `base_commit`, `head`, `target`, `ahead`, `behind`, `dirty`, `mergeable`, `files[]` (`path`, `status`, `additions`, `deletions`), `touches_ci` — plus the additive `mergeable_reason`, and the additive `choices` (`targets[]` = the configured **targets** that exist as branches, in the config's order; `remotes[]` = `[publish] remotes` verbatim) that the **Changes sheet**'s two pickers read. It is a **host** read (never a container), it writes no ref and no working tree (`merge-tree --write-tree` writes an unreferenced tree object, which is its documented cost), and `dirty` counts an untracked file and not an ignored one. Its machine names are `changes::Changes::read`, `changes::Choices` and `http::changes`; its second route is the **Unified diff**.
_Avoid_: Diff viewer, explorer, file tree

**Changes sheet**:
The **Session screen**'s folded section for reviewing and landing a session's branch (spec item 12's UI), triggered by
the changes icon in the **terminal bar** while a live terminal exists and by a Changes button in the **Box** when the session is `stopped` or `error` (ADR-0221).
Closed it takes no height; open it unfolds above the terminal, with the notice, the ahead and behind counts and the
`touches_ci` warning, the target and **Merge strategy** pickers with the Merge button and its disabled reason, rule
3's conflict state with the paths git named, the file list from the **Changes view** with each file's **Unified
diff** behind a tap, and the Publish button last when the machine names a remote. Its disabled reasons are the **Merge** route's own order — a `running` turn, then no target, then the session's uncommitted work — and the refusal it pre-empts describes the same next step. It draws **two** requests, merge and publish: the "ask the agent to commit" and "Resolve with agent" buttons went with the prompt route (ADR-0147 D5), so the agent's half of a refusal is typed in the terminal. Its rules are `web/src/copy.ts`'s functions — among them `mergeBlocked`, `countsLine`, `fileLine`, `ciWarning`, `publishVisible`, `publishQuestion`, `conflictLine`, `mergedNotice` and `publishedNotice` — with tests in `web/test/copy.test.ts`, and its DOM is `main.ts`'s `changesSection`, the one owner of the folded section and both triggers; no gate case may need a browser, so the gate measures that the artifact ships the sheet (ADR-0067).
_Avoid_: Changes panel, diff screens, review page, drawer

**Unified diff**:
The answer to `GET /api/sessions/{id}/changes/diff?path=`: `git diff <base_commit> <head>` as `text/plain`, optionally narrowed to one path. It is the **Changes view**'s second route, on the same repository, the same two-dot basis and the same four `409 no_worktree` refusals; `path` must be a member of `files[]` (anything else is a `404`, so a traversal is impossible by construction rather than by cleaning up), binaries are summary lines rather than bytes, and it is **commits only** — the working tree is `dirty`'s reader. The body is capped at 256 KB (`changes::DIFF_CAP`) with a marker line naming what git printed, and the child is bounded (`changes::COUNT_MAX`) rather than buffered. Its machine names are `changes::diff`, `changes::Diff` and `http::changes::respond_diff`.
_Avoid_: Patch endpoint, file history, blame, diff viewer

**Mergeability**:
Whether a session branch would merge into its target without a conflict, asked with `git merge-tree --write-tree` (git 2.38+), which writes a tree object and touches no working tree. Three answers, not two: `true` clean, `false` a conflict (with the paths in `mergeable_reason`), and `null` with a sentence when the question could not be asked (no target, a git too old). It is not the delete's question — a delete keeps no branch, so nothing asks "could I lose this branch?" any more.
_Avoid_: Conflicts, rebase, apply

**Merge**:
Landing a session branch on a **Target branch**, on the server, never in a container. `POST /api/sessions/{id}/merge` with `{target, strategy?, message?}`; the answer is `{merged_commit, target, strategy}` and nothing about the session row changes, because a merge is neither a transition nor an event. **`delete_session` is named only so it can be refused**: a landing and a delete are two requests, so a body that carries the key — whatever its value, `false` and `null` included — is `422 bad_body`, a request this route cannot make (ADR-0182). Item 12's rules; rules 1–4 and 6 are built. **Rule 1**'s two guards are the route's and refuse a `running` turn (`409 session_running`) and the session's own uncommitted work (`409 dirty_worktree`, the definition of work the **Changes view** calls `dirty`); every other row state is merged. **Rule 5**'s delete retired with it. Its machine names are `merge::merge`, `merge::Merged` and `http::merge`.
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
A landing git could not reconcile, which is rule 3's `409 conflict`: the merge is aborted — the **Temporary merge worktree**'s removal *is* the abort — nothing changes in the project repository, and the paths travel in the envelope's additive `conflicts` key (the only error response with a payload besides `code` and `message`). The paths are read from the **index** (`git ls-files --unmerged -z`), never from a diff, so a repository's `diff.external` or a textconv driver cannot answer the question.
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

### Retrospective

**Retrospective**:
The operator-triggered analysis of the Holosmith project's archived session files that proposes Holosmith-owned
changes to reduce token usage and wall-clock time, and one execution of that analysis.
_Avoid_: Retrospect, audit, scan

**Archived session file**:
One pi session JSONL kept under a Session record's `transcript/`, and the unit a Retrospective analyzes.
_Avoid_: Transcript (retired), log (that is the Session log), recording

**Retrospective report**:
The local markdown file `<data>/retrospect/<UTC stamp>.md` a Retrospective writes, holding findings with evidence and
ticket-ready blocks, Coverage and Session metrics; ten are kept and the oldest is moved to the archive directory.
_Avoid_: Analysis, summary, digest

**Retrospective screen**:
The app screen at `/retrospective` that holds the Run trigger and the history of the last ten Retrospective reports;
one report is drawn at `/retrospective/<UTC stamp>`.
_Avoid_: Retrospect page, reports page, update screen

### Network and credentials

**Egress network**:
The fixed non-internal Compose network `egress` that the four session **proxy service**s are attached to, so a session
network's only way out is through something this build controls. Compose creates it with the stack; the broker
never creates or replaces the proxies or this network. `tls-proxy` is not on it.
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
reach (`selftest::PROXY_TARGETS`), because nothing joins it to a network no session owns — its join is `[linear] mcp`'s, and the probe's network is
nobody's session (ADR-0157).
_Avoid_: Health check, smoke test, probe

**Key proxy**:
A **mode of this binary** (`holosmith proxy key`), run as the fixed `key-proxy` Compose service on the `egress` network
and attached by the broker to every session network under the alias `key-proxy` — unconditionally, because a model call
must work with Internet access off, which is why a **tool key** is spent by the **MCP proxy** instead of by a route
here. Pi is
configured with
`http://key-proxy:8080/<provider>` and a per-session **dummy key**; the proxy validates that dummy against
`/var/lib/holosmith/data/secrets/keys.toml`, swaps in the provider's real key in the header that provider's **API shape** uses, and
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
A **mode of this binary** (`holosmith proxy mcp`), run as the fixed `mcp-proxy` Compose service on the `egress` network,
and attached by the broker to a session network **by the file** — while `[linear] mcp` is `readonly` or `write`, which
is the same word that makes the backend write the session's **MCP server** file (`config::LinearMcp::configures`,
ADR-0157). So a session with
Internet access off does read and write Linear through it, and what keeps that from being ADR-0046's "topology" broken
is how narrow it is: one container, one host, the endpoints `key::TOOLS` names, and the real key spent here and never in
a mount — the same class of exception the **key proxy** is. A tool's MCP client is configured with
`http://mcp-proxy:8090/<tool>/<endpoint>` and the session's **dummy key**, which is the entry the backend writes into
the session's **MCP server** file on every start while `[linear] mcp` is not `off`; the proxy selects the tool row and
endpoint from `key::TOOLS`, swaps in the stored key in the header that row names, and forwards over TLS through the
shared plaintext-to-TLS relay (`relay`). The method and every header that is not hop-by-hop or a credential pass
through, so `POST`, `GET` (an event stream), `DELETE`, `Mcp-Session-Id` and `MCP-Protocol-Version` all reach the host,
and the answer is streamed
rather than held. It mounts the key store's directory read-only as the owner, as the key proxy does, and it is a fixed Compose service of
its own rather than a route on the key proxy because that one is attached unconditionally and stands on the egress
network (ADR-0099, ADR-0157). Its machine names are `mcpproxy::{Route, MCP_PROXY_NAME, MCP_PROXY_ALIAS, MCP_PROXY_PORT, CLIENT_FILE}`,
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
prompt. The file and the **MCP proxy**'s join are one answer: `off` writes no file *and* leaves the proxy off the
session's network, so a network-off session reaches the Linear it is configured with and nothing else (ADR-0100,
ADR-0157). Its machine names are
`mcpproxy::{client_config, url, CLIENT_FILE, SERVER_NAME}` and `config::LinearMcp` — with
`config::LinearMcp::configures` the one predicate its file and the **MCP proxy**'s join both read.
_Avoid_: MCP config, MCP endpoint, tool gateway, linear.json

**Egress proxy**:
A **mode of this binary** (`holosmith proxy egress`), run as the fixed `egress-proxy` Compose service on the `egress`
network and attached by the broker to each session network that allowed internet access. It is the only route from a
session network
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
spec item 2 forbids. `egress-proxy` is both the fixed Compose service/container name and the session network's
**alias** — one string for both.
_Avoid_: Proxy auth, proxy token, credentials

**Session network**:
The private internal Docker network one session's container joins: `agents_<id>`, created `--internal` so that
nothing on it has a route out — no internet, and no way to another network's gateway. Only the session's container,
its companions, and the fixed proxy services the broker attaches join it.
Its machine names are `container::network_name` (the `agents_` prefix, spec item 2) and
`docker::create_internal_network`. **Measured**: an internal network still *reports* an IPAM gateway, and that
gateway answers from inside it (ADR-0044) — so "no route out" is the property, not "no gateway"; the attached
proxies are what a container's only way out runs through.
_Avoid_: Agent network, container network, sandbox network, bridge, net

**Internet access**:
The per-session choice of whether the machine's egress proxy is joined to the session's own network
(`sessions.network`; `network_default` is only the create form's starting state, never a body's default). **Off by
default.** It is **topology, not configuration**: a session's container carries the same `HTTPS_PROXY` either way,
and what changes is whether anything answers on that address — so "off" means nothing outside the machine is
reachable **except the proxies joined by something other than the checkbox**: the **key proxy**, always, the
**pinned-source proxy**, always, and the **MCP proxy** while `[linear] mcp` configures one (ADR-0157, ADR-0199). The **boot** measures the egress proxy's half of that (a
network nothing is joined to reaches nothing, and joining the proxy is what changes it) and `case_internet_toggle`
measures a **session's** (the row's choice, the two networks it produces, and the same choice after a resume — with the
MCP proxy on both of them, which is the other half of the decision). Its machine names are `sessions::NewSession::network`,
`DockerBackend::apply_egress_proxy` and `selftest::PROXY_TARGET`; the phrase an operator reads is the create form's own
label in `web/src/main.ts`.
_Avoid_: Network flag, online mode

**Control listener**:
The HTTP listener that serves the app and the API. The machine's only control listener (ADR-0151); it stays on loopback
and the external HTTPS listener is the **TLS proxy** (`tls-proxy`, ADR-0213).
_Avoid_: API port, main port

**Control origin**:
The origin of the control listener, spelled the way a browser spells it: scheme and host, plus a port only when it is not the scheme's default (`Origin::with_port`). The **TLS proxy** requires this to be an `https://` origin on port 443 and derives its site hostname from it; `allowed_hosts` remains separate.
_Avoid_: App URL, hostname

**App shell**:
The page the control listener serves at `/`: the app's name, version, uptime, machine name and draining state, read
from the health endpoint. It holds no sessions yet.
_Avoid_: Home page, landing page, index, SPA

**Health endpoint**:
`GET /api/health` on the control listener: the five keys `name`, `version`, `uptime_s`, `machine_name` and
`draining` of the running controller, and the one endpoint no guard applies to. Never the same thing as a status
report: it answers about one running process and asks no other machine.
_Avoid_: Status, ping, heartbeat, healthcheck

**Guard**:
One of the four checks the control listener makes on a request that is not a health probe: the Host allow-list, the control origin, the JSON client header, and the owner. A route cannot skip them.
_Avoid_: Filter, middleware, auth

### Operations

**Status command** (retired):
Retired as a CLI verb; the stack's state is `docker compose ps`, its logs are `docker compose logs`, and a session
list is `GET /api/sessions`. The health endpoint answers about the running controller, and `doctor` is the
measurement of the composed environment.
_Avoid_: Health, healthcheck, ping, machine state

**Uptime**:
How long the **running** controller has been up, in seconds, as its own health payload reports it (`uptime_s`, from
`Runtime`). It is a fact about a process rather than about a machine: a stopped controller has no uptime, and a
restarted one starts a new count. `docker compose ps` shows whether the service is running.

**Uninstall**:
Retired as a CLI verb. Stack teardown is `docker compose down`; deleting the root/data directory is a separate explicit filesystem action by the operator and is never automatic.
_Avoid_: Teardown command, remove command, deploy --reverse

**Session toolchain**:
What a session's container carries of the compiler its tree is written in, as part of the **fixed** set: rustc, cargo,
rustfmt and clippy at the toolchain `compose.yaml`'s `x-build-args` pins under `HOLOSMITH_RUST_IMAGE`, the musl target,
and its musl.cc cross linker. There is no package key and no toolchain label: everything a recipe installs is fixed, so
no config key removes it and none moves its version. The compose pin holds the base's whole reference — tag and digest
— and every recipe with a rust stage takes it as `ARG HOLOSMITH_RUST_IMAGE`, so no recipe holds the digest and a bump
is one edit in `compose.yaml` (ADR-0118). For this repository that recipe is a **project image**'s, `docker/Dockerfile`,
which is what makes this tree the first project to bring a recipe of its own (ADR-0126). A session can therefore run
`cargo fmt`, `cargo clippy`, `cargo test` and `npm test` (ADR-0105) out of the **Vendored crate set** it carries too.
The Compose **workspace service** carries the same pinned toolchain for tests and the full gate
(`docker compose --profile workspace run --rm workspace scripts/verify.sh`); a Sysbox session whose inner daemon
answers `docker info` runs `scripts/verify.sh` directly in that session (ADR-0200), while a plain `runc` session has no
Docker daemon and runs only the daemon-free half.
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
Retired. Deployment images are built by `docker compose build`; `scripts/build.sh` survives only as a test helper inside the **workspace service** and is never part of deployment.
_Avoid_: Build script as deployment, release artifact

**Version**:
The semantic version of the `holosmith` binary itself, such as `0.1.0`. It is not a Release and never a synonym for one. Kept in `VERSION` at the repository root and nowhere else: `build.rs` reads it into the binary, and both manifests hold `0.0.0` so that a bump never moves `Cargo.lock`, whose digest `scripts/check-crate-set.sh` compares against the crate set this project's image vendors.
_Avoid_: Release, build, build number

**Git tag**:
The tag the binary was built from, or the short commit sha when no tag exists.
_Avoid_: Commit, release version, build id

**Pinned pi version**:
The one pi version that the build, `doctor` and the base image all read, pinned once in `compose.yaml`'s `x-build-args`
under `HOLOSMITH_PI_VERSION`. Its machine name is `pi_version`, in the binary's output and in any later config key.
_Avoid_: Pi version, agent version, latest pi

**Migration** (retired):
Retired with ADR-0202: there are no numbered migration files and no migration runner. A schema change edits the single
embedded `schema.sql` and bumps `SCHEMA_VERSION`.
_Avoid_: Patch, upgrade script, version script

**Contract migration** (retired):
Retired with the migration framework; there is no migration sequence or expand/contract release window.
_Avoid_: Cleanup script, destructive migration, breaking migration

**Schema version**:
`SCHEMA_VERSION = 12`: the version of the one embedded `schema.sql`, which `version` reports and the database records
in `schema_version`. A missing or empty database creates the schema and records that version in one transaction; a
database recording another version is refused before any write with the sentence naming the database path, the
recorded version, the schema this build uses and the data directory to delete and recreate (`state::schema::mismatch_sentence`).
The application never automatically deletes a mismatched database.
_Avoid_: DB version, migration count, schema revision

**Previous schema** (retired):
Retired with ADR-0202; there is no prior-release schema snapshot or subset test.
_Avoid_: Old schema, baseline schema, schema history

**Release**:
Retired as a host-install concept; there is no release directory or `current` pointer. A deployed stack is the Compose services built from a checkout, identified by their local image content rather than a versioned release tree.
_Avoid_: Version, build, deploy

**Release tree**:
Retired with the deploy lifecycle and host binary releases; there is no host release directory or `current` symlink.
_Avoid_: Releases directory, install tree, versions

**`current`**:
Retired with the release tree; nothing is switched by symlink and Compose names the service images directly.
_Avoid_: Pointer, live link, symlink target

**Candidate**:
Retired with the signed release manifest and deploy-script promotion path.
_Avoid_: Source, target, pending release

**Promotion**:
Retired with the deploy script and signed release manifest.
_Avoid_: Deploy, rollout, release

**Update**:
Replacing the Compose stack from the **Deployment checkout**'s local `master`, typically `docker compose up -d --build`, either by hand or through the **Updater**. Running sessions are dropped; there is no drain and no candidate tree.
_Avoid_: Self-update, promote, rebuild

**Could not verify** (retired):
Retired with the deploy script and promotion report. The gate still answers exit 4 when a pinned fetch did not answer,
printing `UNREACHABLE <case>` and stopping the run (ADR-0111, ADR-0167); a `SKIP` is not that, because a skipped
case leaves the gate green.
_Avoid_: Refused, failed, skipped, unverified

**Prune**:
Retired with the release tree and deploy script.
_Avoid_: Cleanup, rotation, retention, garbage collection

**Rollback**:
Restoring the previous **Deployment state** by rebuilding its recorded commit from local git history when an **Update** fails to come up.
_Avoid_: Revert, downgrade

**Smoke run** (retired):
Retired with the deploy script and its candidate check; a project's image is exercised in its own CI with
`holosmith image run <project> -- <cmd>`.
_Avoid_: Smoke test, self-test (that is `doctor`'s network measurement), canary, healthcheck

**Smoke config** (retired):
Retired with the smoke run and deploy script.
_Avoid_: Test config, temporary config, sandbox config

**Smoke image** (retired):
Retired with the smoke run and deploy script; the gate's own image cases cover the base and project image builds.
_Avoid_: Test image, session image (that is the product one), fake image, mock image

**Remote deploy**:
Retired with the deploy script. A machine is deployed from its own checkout with Docker Compose.
_Avoid_: Remote install, push, upload, scp

**Deploy phase**:
Retired with the deploy script; Compose builds and starts the services without a phase list.
_Avoid_: Deploy step, stage, deployment, install step

**Image build**:
One `docker build` this program runs on a host, of two shapes, both lazily built by the broker. The first is the
session **base image**, `holosmith-base:<version>`: from the embedded generic recipe, carrying pi at the pinned
version, the delegation extension at its own pin, node, git, CA certificates, openssl and `procps`, and
nothing else. It is the session image for a project that carries no recipe of its own, the base a project's recipe
extends, and the value `base_image` defaults to (ADR-0114, ADR-0117, ADR-0123). The second is a **project image** —
`hs-<project>:<digest>`, which for this repository is `hs-holosmith` over `docker/Dockerfile`, so the toolchain this
tree needs is a project's recipe and not a product image (ADR-0126): the project root as a directory context, run
lazily by the container step of the first session that needs it and by `holosmith image build`, under a per-image lock
and the machine's, with its whole log at `<data>/images/<repository>.log` (ADR-0124). Either shape has the internet and
the session it produces does not. The Compose stack's service images — `holosmith-controller:local`,
`holosmith-broker:local`, `holosmith-proxy:local`, `holosmith-tls:local`, `holosmith:local`, `holosmith-workspace:local`,
`holosmith-updater:local` and `holosmith-dictation:local` — are not these: `docker compose up -d --build` builds them from the root `Dockerfile`
targets and `compose.yaml`'s `x-build-args`.
There is no product proxy image and no product build verb.
Its machine names are `images::Kind`, `images::ensure`, `images::Input`, `images::base_image`,
`projectimage::{resolve, Build}` and `imagebuild::{ensure, ensure_base}`.
_Avoid_: Container image, docker image, image pull, base image

**Machine build cache**:
The host-owned BuildKit layer cache that host image builds may populate and a Sysbox session's inner daemon may
import read-only. Generic base layers are machine-scoped; project-recipe layers are scoped to one project. The shared
cache content is never written by a session; only a per-session lock file overlaid at `index.json.lock` is writable.
_Avoid_: Shared Docker storage, global cache, preloaded image, session cache

**Project image**:
The image one project's sessions run, resolved from that project's own tree: `hs-<project>:<digest>` when the project
carries a recipe at the path its **Project file** names (`docker/Dockerfile` when it names none, `projectimage::DEFAULT_RECIPE`), and `base_image` when it does not. The digest is the SHA-256 of
the recipe's bytes and the base image's tag — the file's own bytes are not in it, so moving a recipe with identical bytes
keeps the tag — so the whole currency question is whether that tag exists and no `org.holosmith.*` label is written or
read. The build context is the project root, which Docker filters by the project's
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
_Avoid_: Agent image (removed with ADR-0126), base image, custom image, per-project build

**Image label**:
One of the four `org.holosmith.*` values the lazily built session base image carries — version, git tag, pinned pi and
the SHA-256 of the binary it was built from — written by the base recipe from build arguments and read back by
`images::ensure`'s base currency rule and by `doctor`'s `image` finding. The digest is what makes a **rebuilt**
artifact a rebuild: `git describe` is the same for two builds of the same commit, dirty tree included. A recipe's
package set is a literal in the recipe, so there is no label for it: an image built by a release whose recipe differed is stale through the
digest, which moves with the `include_str!`ed recipe. Project images are content-addressed and carry no labels; Compose
service images are built from root Dockerfile targets and carry no versioned product labels. An image with no Holosmith
labels is one another tool built (`pi-agent:local`), which is a supported machine rather than a mismatch. Its machine
names are `images::LABEL_VERSION`, `LABEL_GIT_TAG`, `LABEL_PI` and `LABEL_BINARY`.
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
The deployed-stack check command: `doctor --quick` reports the composed environment's checks — `compose`, `docker`,
`git`, `merge`, `disk`, `database`, one `project` line per project, `runtime`, `device`, `archive` and, only when
dictation is enabled, the `dictation` model finding — and `doctor --full` adds `openssl`, the network self-test, the
four fixed session proxy services, the configured image's pi version and labels, the controller's `/api/health`, one
`tool-key` line per tool, one `linear` line and, when dictation is enabled, the `dictation` backend/overlay
comparison. Disabled dictation prints no `dictation` line at either depth. Its exit code
is non-zero iff a **finding** failed. Its machine names are `doctor::run`, `Depth`, `Tools`, `Machine` and `Report`;
the network self-test keeps its own `selftest::Outcome`, which is the report's entry for that check and not a second
vocabulary.
_Avoid_: Healthcheck, verify

**Finding**:
One check's answer: the check's word, whether it **passed**, **failed**, is **unknown** or is **information**, and the
sentence the operator reads. Only a failure changes `doctor`'s exit code; an unknown is "this check produced no
verdict about whether this deployed stack may run here", and its sentence says what was missing and what does need
it. An information is neither a verdict nor a failure — a fact an operator is better off knowing, such as a project
whose sessions have no compiler — and the word after the check is `info`.
_Avoid_: Result, verdict (`Verdict` is the schema's word), status, note (an information is a finding, counted in the tally)

**Admin socket**:
The local unix socket used for commands that must never be reachable over HTTP: `<admin dir>/drain.sock`, 0600 in a
0700 directory whose own protection is the whole authorisation. Its one verb is the **drain**.
_Avoid_: Control socket, IPC

### The installed app

**Navigation**:
One press that changes which of the two screens — the **Sessions screen** or the **Session screen** — the page draws,
drawn by the page rather than loaded: `main.ts`'s `navigate` lets the drawn screen go, reads, draws, and only then
pushes a history entry, so the browser never paints the **Shell seed** between two screens (ADR-0181). The address
decides the screen (`screens.ts`'s `screenFor`) and the press decides what history does (`navigationOf`): `noop` for
the address the page is already at, `replace` for a stale address whose screen is already drawn, `push` for a screen
not on show — and a back or forward press is `popstate`'s draw in place. **A navigation is not a load**: there is no
route table beyond the two screens, no data cache and no dependency, and what a screen leaves running is
`leaveScreen`'s to undo.
_Avoid_: Load, reload, page transition, router, route

**Shell seed**:
`web/index.html`'s body — the **app bar** as `main.ts`'s `appBar` draws it, the mark and the wordmark, with no version
and no gear — which is what a browser paints between the document and the first screen the page draws. It is the bar
rather than a placeholder, so a cold load, a home-screen launch and a shared link all look like the app they are
opening (ADR-0181). It is not the build placeholder in `web_embed.rs`, which is a sentence about an app that was never
built (ADR-0007), and it is not a pi-home seed either: that is a file a session reads, and this is the shell's own
markup.
_Avoid_: Loading screen, splash, skeleton, placeholder

**Installed app**:
Holosmith running from a home-screen icon rather than a browser tab: `display: standalone` from the **app manifest**,
or iOS's own `navigator.standalone`. It is not a second build — the same shell, served from the same origin, and a
cache-less **service worker** is what Chrome's install check reads before it offers one at all (ADR-0163). There is
no notification channel behind it (ADR-0147).
_Avoid_: Native app, wrapper, home-screen shortcut

**Service worker**:
`/sw.js`, the file a browser must find before it treats the page as an app: a `fetch` listener with an empty body, and
nothing that answers a request or caches one. A worker that cached would be a second copy of an app a deploy cannot
move, so every request is the network's (ADR-0017, ADR-0163).
_Avoid_: Worker script, offline cache, app cache

**App manifest**:
`/manifest.webmanifest`, shipped in the app and served as `application/manifest+json`: the browser's own identity for
it (`id`), name, `start_url` and `scope` `/`, the words' `lang` and `dir`, `display: standalone`, the theme and
background colours, and the **app icons**. Its shape is a node test's (`case_pwa` reads the file's own bytes, because
no node test can see a served content type).
_Avoid_: PWA config, web app config

**App icons**:
The four checked-in PNGs the app ships — 192 and 512 `any`, 512 `maskable`, and 180 for iOS's `apple-touch-icon`
link — because iOS will not take an SVG home-screen icon and Chrome will not offer an install without both `any`
sizes. Generated once, outside the build, and committed as bytes.
_Avoid_: Favicon (that is the separate SVG the tab shows), logo

