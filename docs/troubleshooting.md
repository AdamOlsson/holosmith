# Troubleshooting

Read this when something refuses, or when the unit will not stay up. [Back to README](../README.md).

## Is it serving?

```bash
systemctl --user status holosmith.service --no-pager
curl -fsS http://127.0.0.1:8080/api/health
```

`active (running)` and a JSON body is the machine working. `activating (auto-restart)` means the preflight refused:
`holosmith doctor --quick` and `journalctl --user -u holosmith -n 30` say why, and so does a failed deploy phase.

A deploy prints `deploy: mode: <mode>` and then one line per phase,
`deploy: <phase>: <ok|changed|skipped|failed>` — the mode's list in order, and the first `failed` ends the run. `ok`
found nothing to do, `changed` did something, `skipped` did not run (its sentence says why — a plan, a hub's images, a
tree whose unit is not the one your manager loads) and `failed` stopped the run. A failed phase's line has the log path
under it when the failure belongs to a switch (`deploy: failed: health — log: <data>/deploy.log`), and every phase
line is in that log either way. The rest of the line is the phase's own detail: the preflight's tally and
what it repairs, the gate's `SKIP` count, the release it wrote. `--verbose` adds every child's argv and output on
**stderr**, so `scripts/deploy.sh > out` keeps the record and throws the narration away. `--dry-run` prints the same
lines as a plan and writes nothing at all.

## Deploying a machine that has no checkout

The deploy is a script, and `--ssh` carries it: from a checkout, `scripts/deploy.sh --ssh user@host` copies **five
files** to the target and runs them there. By hand, the same five files are the tree, which is the shape the script's
own `repo_root` derives from `BASH_SOURCE`:

```text
<dir>/scripts/deploy.sh
<dir>/scripts/deploy/config.toml.in
<dir>/scripts/deploy/holosmith.service.in
<dir>/scripts/smoke.sh
<dir>/dist/<triple>/holosmith
```

Keep them together and run `<dir>/scripts/deploy.sh --no-build` — `--binary <dir>/dist/<triple>/holosmith` names the
artifact explicitly if you put it elsewhere. **The two templates are not optional**: the config and the unit are
rendered from them, so a copy of the script alone installs a machine whose unit nothing can write, and the run refuses
before it writes anything when one is missing. The smoke script is not optional either: it is the candidate check the
smoke phase runs, so a copy without it cannot prove a release. `/tmp` is a bad home for the copy, because a temporary directory is
commonly mounted `noexec`.

## When a deploy refuses

Every ending names the phase, the file or the fact. A **refusal** is one `deploy.sh: …` sentence on stderr and the
report ending `refused`; a **failed phase** is its line in `<data>/deploy.log` as well. Read in this order:

- **the mode** — `deploy: mode: install|repair|upgrade|rollback` is decided from bytes and no flag forces it. A
  `--binary` you meant as an upgrade that reads `repair` is the *same bytes* the tree already holds, which is nothing
  to fix; one that reads `install` on a machine you know is deployed means `current` does not resolve, and
  `holosmith doctor --deploy` says so.
- **`preflight`** — `holosmith doctor --quick` is the same list without the deploy's three remarks, and its failing
  finding carries the command that fixes it.
- **`gate`** — a `--with-gate` run that ends `refused`, `stale crate set` or `could not verify` stopped **before**
  anything was asked of the machine: nothing was drained, nothing was switched, nothing was written. A `refused`
  ending's sentence quotes the gate's own failing line — `FAIL <case>/<assertion>` with the detail under it, or a
  test's first `panicked at` — and `<data>/update.log` holds the rest of what the gate printed. `stale crate set` is a
  host act — the candidate tree's `Cargo.lock` or `web/package-lock.json` is not the set the gate's own image vendored,
  so `cargo fetch --locked` in the candidate tree and a rebuild of its image are the fix. The ending's word is the exit
  code's name: the check it comes from covers both of those locks.
- **`health`** — a restarted release that did not answer in twenty seconds. An upgrade puts `current` back once and
  polls again; a rollback does not guess. `journalctl --user -u holosmith.service` says what it printed, and the line
  names the log.
- **after a drain** — the machine stays **draining** (reads answer, a create or a resume refuses `503 draining`) and the
  line says so: `systemctl --user restart holosmith.service` is the one thing that clears it.

## When something refuses

| What you see | What it means |
| --- | --- |
| `403 bad_host` | the `Host` sent is not in `allowed_hosts`: add the exact name. `localhost` and `127.0.0.1` always load, `[::1]` does not |
| `403 bad_origin` | a write whose `Origin` is not `control_origin`, character for character, port included — a scheme or port change needs a restart |
| `403 bad_client` | the request carried neither `X-Holosmith-Client: 1` nor a JSON content type: a stale tab, a script or `curl`, not the app |
| `403 bad_owner` | `owner` is set and no matching login header arrived: unset it, or point the proxy at the right login |
| `409 cap_reached` | `max_live_sessions` reached with nothing idle to evict: stop or delete a session |
| `507 disk_floor` | free space below `min_free_gb` on the data root: free space or lower the key, then restart |
| `409 unsaved_work` | the session's worktree could not be snapshotted, so the delete would lose work. The message carries git's own words; the sheet's *Delete anyway* (or the section below) is the way past it |
| `422 git_not_directory` | the project has no `.git` directory, has submodules, or sets `extensions.worktreeConfig` |
| unit restart-loops on `perms` | something under the data root is not owned by its owner — a `sudo` wrote it. Fix it with the command below |
| session `error` at the container step | `docker ps`, `holosmith logs --session <id>` and `docker image ls` name it |
| a tool call fails at `mcp-proxy:8090` | the MCP proxy is not running (`holosmith status` says so, and `doctor --full`'s `proxy` line names it), `[linear] mcp` is `off` (that mode writes no `mcp.json` and leaves the proxy off the session's network), or no key is stored — `key set <tool>` is what stores the one it spends, and `doctor --full`'s `linear` line says which of those other two it is. Internet access is not one of them: the join follows the file, so a network-off session reaches the proxy (ADR-0157). A `fetch failed` for a server named `linear` is a repository's own `.pi/mcp.json`: it points at the public host, which a session cannot reach — the machine's server is `holosmith-linear` and a project's entry never replaces it |

## A delete that refuses: `409 unsaved_work`

A delete snapshots the session's uncommitted work before it removes anything, and this refusal means that snapshot could
not be taken — so the request discards nothing and the session is exactly where it was. **A session whose worktree is
not there at all is not this refusal**: there are no files to save, so the delete goes through.

The sentence names the cause, and there are two of them:

- **the worktree is unreadable** — git's own words are in the message (`fatal: not a git repository`, a permission
  denied, a repository git cannot read). Fix what it names and delete again; that is the answer that keeps the work.
- **the worktree is not there at all** — a provision that failed before its worktree step, or a directory an operator
  removed. This one does not refuse: a path with no directory under it holds no work, so the delete goes through and an
  `info` line says the worktree was already gone. If a delete refused, it is not this cause.

When the work is real and the snapshot cannot be taken at all, the only other answer is to discard it deliberately.

In the app, the sheet that showed the refusal also grows a third button, **Delete anyway**, which sends the same request
with `?force=true`. A machine with no app in front of it — a hub, a phone that will not reload, a script — sends it
itself, and the `Origin` is this machine's `control_origin` character for character — the loopback aliases are the one
exception — because a write without it answers `403 bad_origin` before the delete is read:

```bash
curl -fsS -X DELETE http://127.0.0.1:8080/api/sessions/<id>?force=true \
  -H 'Origin: http://localhost:8080' \
  -H 'Content-Type: application/json' -H 'X-Holosmith-Client: 1'
```

A `202` is the accepted delete; the `kept` key in its body says what survived (`recovery` is the command that brings a
snapshot back). `force` forgives the failed snapshot rather than skipping it: the snapshot still runs, so a retry that
succeeds keeps the work it saves.

The record is the log, and both lines name the session: the server prints
`the WIP snapshot refused the delete; the row is where the operator left it` with the error it refused on, and the
`info` line `the session has no worktree to snapshot, so the delete had nothing to save` for the harmless case — so a
failed provision is visible without being an alarm.

**The daily expiry never forces.** A row whose snapshot fails is skipped and is a candidate again tomorrow; a row with
no worktree is removed like any other. Discarding work is an operator's decision, and a policy has nobody to ask.

## The `perms` restart loop

Something under the data root is not owned by the data root's owner — a file from an older install, or one a `sudo`
wrote before this build refused it. The next boot's `ExecStartPre` refuses, so the unit restarts forever:

```bash
sudo chown "$(id -u):$(id -g)" ~/.local/share/holosmith/data/secrets/keys.toml
```

## A session that never leaves `error`

```bash
docker ps
holosmith logs --session <id>
docker image ls
```

The product images are `holosmith-proxy:<version>` and `holosmith-base:<version>`. This project's own image is a
project's, so it is `hs-holosmith:<digest>` — the digest over `docker/Dockerfile` and the base image's tag — and
`scripts/project-image.sh tag` prints it.
