# Requirements

What a machine needs before it runs sessions, and what a deploy writes. Read this if you are preparing a machine,
or wondering why one dependency is there. [Back to README](../README.md).

What a **server** needs. A hub runs no sessions: it needs systemd and space for its own database, and
`scripts/deploy.sh` on a machine whose config says `role = "hub"` asks neither Docker nor git question. The file comes
first: `--role hub` is the half a run installs, the role a machine ends with is that half's union with the config's own,
and a fresh machine's default is `both` — so `--role hub` on one builds no images and still asks both questions.

| Dependency | Why |
| --- | --- |
| Linux with systemd (a promotion's job needs **240 or newer**) | `scripts/deploy.sh` enables `holosmith.service` in your user manager, and linger is what starts it at boot; a promotion's job asks for `StandardOutput=truncate:` and `StandardError=truncate:`, which is systemd 240's spelling — a 239 does everything else, sessions included, and a press on one is refused with the version it reports (ADR-0125) |
| Docker Engine | every session is a container on its own `--internal` network, with three proxies beside it: `hs_egress`, `hs_key` and `hs_mcp` |
| git 2.38 or newer | a session is a worktree plus an `agent/<id>` branch; merges use `git merge-tree --write-tree` |
| a provider key | `opencode-go` (the default), `anthropic`, `openai` and nine more — a name it does not know is refused with the full list |
| free space | `min_free_gb` (default **20** GB) on the data root: checked before a boot and before a create |
| openssl | `holosmith proxy key` reads a provider's certificate through it, because the artifact is static and has no TLS stack |

Optional, for reaching the machine from other devices:

| Dependency | Why |
| --- | --- |
| Tailscale | the tailnet path: an HTTPS name, phone access from anywhere, machine-to-machine forwarding |

Nothing else is required: no Python or Node runtime, no database server, no reverse proxy for the local path.

## What a deploy does

`scripts/deploy.sh` is the whole lifecycle, and it is the command to know. It is a **repository script** — run from a
checkout of this tree, which is what carries it — and it decides one of four **modes** from the machine's bytes rather
than from a flag: nothing at `current` **installs**, exactly these bytes **repair**, anything else **upgrades**, and
`--rollback` goes back one release. An install is the first run:

- **probes before writing anything**: `doctor --quick --deploy` answers whether this machine could run an install,
  and a held port or a wrong mode in the tree is a remark rather than a refusal because the run is about to fix it;
- writes the tree under `~/.local/share/holosmith`, the config at `~/.config/holosmith.toml` and the user unit
  beside it, and builds the two product images from the embedded recipes — minutes on a fresh machine, a read on any
  later one;
- enables `~/.config/systemd/user/holosmith.service` through **your own** systemd manager and starts it;
- sets `loginctl enable-linger`, so the daemon starts at boot rather than only while you are logged in. On a machine
  whose polkit refuses that, the run says so, prints `sudo loginctl enable-linger $USER`, and carries on — the
  machine serves either way;
- waits for `/api/health`, then prints the control URL and the one next step.

Re-running changes nothing: a second run of the same tree is a **repair**, three phases that measure the machine and
write nothing. `--dry-run` prints each phase's plan and writes nothing at all, and the phase lists are in
`scripts/deploy.sh`'s header. The unit executes `<root>/current/holosmith`, so where the artifact was built or
downloaded to stops mattering.

The state is one directory, `~/.local/share/holosmith`, and the config is one file,
`~/.config/holosmith.toml`. `holosmith config show` prints the resolved config with every default,
`config validate` checks an edit and `config edit` opens it; `docs/config.md` documents every key. `holosmith key
list` prints which providers and tools have a key, never the values.

`min_free_gb` (default 20 GB) is the one value to fit to the machine — `doctor` refuses below it, and a refusing
`serve` is a unit that restart-loops.

## The provider key

`holosmith key set <provider>` reads the key from stdin only, never argv, and writes it to
`<data>/secrets/keys.toml` with mode 0600. On a terminal it asks for the key and hides it as you type, so Enter
is what finishes it; `printf '…' | holosmith key set <provider>` reads the same value to EOF, for a script. Run it
as yourself: the file's owner must be the data root's owner, or
`doctor`'s `perms` finding fails and the next boot's `ExecStartPre` refuses to start the unit. No restart is needed —
the key proxy reads the store per request, and the container only ever holds a per-session dummy.

A tool's credential lives in the same file: `holosmith key set <tool-id>` stores one — `linear` is the tool this build
knows — and `holosmith key revoke <tool-id>` forgets it. The MCP proxy (`hs_mcp`, reached by a session at
`http://mcp-proxy:8090/<tool>/<endpoint>` with the session's dummy key) spends it, and it is joined to a session's
network while `[linear] mcp` configures that session — so a session with Internet access off still reads and writes
Linear, through the one proxy, and reaches no Internet (ADR-0098, ADR-0099, ADR-0157). [Rotating a tool key](keys.md)
is the runbook for that credential, including the `tool-key` and `linear` lines that say whether the host accepts the
stored one and whether there is one at all.

## Deploy, and what is not a verb

There is no `holosmith install`, `holosmith deploy` or `holosmith upgrade`: the lifecycle is the script, and the
artifact is the server (ADR-0134). Read the script's own header for the modes, the phase lists, what a run writes and
its four exit codes; the three flags that matter from a shell are `--dry-run` (a plan, writing nothing), `--root DIR`
(an install tree you own, which is how the gate and a demo drive the whole thing) and `--ssh user@host` (the same run
on another machine, carrying the script, its two templates, the smoke script and the artifact).

A machine whose account can already open the Docker socket and which has no config file needs nothing else. The one
action that is still yours is `sudo usermod -aG docker $USER`: the preflight fails on a socket it cannot open, so the
run refuses before it writes anything rather than installing half a machine.

## Building from source

Rust 1.100+ (edition 2024) on `PATH` — `pins/rust.txt` holds the version, and `scripts/build.sh` refuses a compiler that
is not it — and Node.js and npm for `web/`. The one musl cross compiler the shipped target needs,
`x86_64-linux-musl-gcc`, is the tree's rather than the machine's: the script takes it from `PATH` when it is there,
then from this tree's `toolchains/`, and fetches the tarball `docker/Dockerfile` pins — checked against the recipe's
SHA-256 before anything is extracted — into `toolchains/` when neither has one (ADR-0120). SQLite is compiled from
source, so the C toolchain crosses too. `scripts/build.sh` builds the web app first and then the static artifact, which
lands in `dist/<triple>/holosmith` with its digest beside it; `scripts/verify.sh` is the gate. Put the artifact in a
directory on your `PATH`; the README's quick start uses `~/.local/bin`. `AGENTS.md` has the repository rules.
