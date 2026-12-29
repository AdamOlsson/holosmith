# Rotating a tool key

Read this when a session's Linear tools stop answering, or when you are rotating the key on purpose. The provider
keys a model call spends are [the README's quick start](../README.md); this page is about the **tool** table, which
holds a credential for a host the agent talks to directly.

[Back to README](../README.md).

## The commands

The operator CLI runs through the Compose `cli` service and reads the same `/var/lib/holosmith/config.toml`:

```bash
printf '%s' '<new key>' | docker compose --profile cli run --rm -T cli holosmith key set linear   # store the new one
docker compose --profile cli run --rm cli holosmith key list                                     # what this machine holds
docker compose --profile cli run --rm cli holosmith key revoke linear                            # forget it
docker compose --profile cli run --rm cli holosmith doctor --full                                # does the stored one still answer?
```

**Store the key, then set the mode.** `[linear] mcp` is what tells a session's agent to use Linear at all, and it is the
same word the MCP proxy's attach rule reads — but neither of them has anything to spend until a key is stored, so a
machine whose mode is `readonly` or `write` with no key answers every Linear tool call `503`. `doctor --full` prints
that as a `linear: fail:` line, and the order above is what avoids it: `key set linear`, then edit `[linear] mcp` in
`/var/lib/holosmith/config.toml`, then restart the controller (`docker compose restart controller`) so the next
session start reads the new mode. A key store or rotation needs no restart; changing `[linear] mcp` is a config edit
and needs that controller restart.

`key set` reads the key from **stdin only**, which is why the line is a pipe: a key on the command line is a key in
the process list, in your shell's history and in whatever a crash report captured. Piped through `-T`, the command
reads to the end of the input with no prompt; run on a terminal with `docker compose --profile cli run --rm cli
holosmith key set linear` it prints one sentence and turns the echo off, so the key does not show as you type it. The
value is never printed back. A `key list` line for a tool carries the word `(tool)` — `linear (tool)` — because a
provider id and a tool id are two different credentials and only one of them has a proxy.

`key revoke linear` is the other half of a rotation and is idempotent: a tool with no stored key is the state you
asked for, so it prints one sentence and exits 0.

## A key rotation needs no restart

Store the new key and the next tool call spends it. Nothing is restarted for a key rotation, and nothing has to be:

- the MCP proxy (`mcp-proxy`) reads `/var/lib/holosmith/data/secrets/keys.toml` **per request**, so the file is the
  live value rather than a startup copy;
- the `mcp-proxy` Compose service mounts the store's **directory** read-only as `HOLOSMITH_UID:HOLOSMITH_GID`, not the
  file — a file mount pins the inode, so the temp-file + rename `key set` writes would be invisible to a process
  holding it;
- a session's own configuration never holds the real key. Its `pi-home/mcp.json` carries the session's **dummy**, and
  the real key is swapped in by the proxy on the way out.

So a key rotation is a file write, and the first evidence that it worked is the next tool call. `doctor --full` via the
cli service is what tells you *before* a session finds out.

## What `doctor --full` says about it

`doctor --full` runs the same checks as `--quick` plus openssl, the network self-test, the four fixed session proxy
services,
the session image's pi version and labels, the controller health, one `tool-key` line per tool and one `linear` line.
It exits 1 when a finding fails; the report is the measurement, not a gate.

| Line | What it means |
| --- | --- |
| `tool-key: pass: the stored linear key answered 200 for POST /mcp on mcp.linear.app, and [linear] mcp is readonly, …` | the host accepted the stored key and the mode configures a session with it, so the next tool call of a session that may reach the proxy spends a good one; the line names the mode it read — `readonly` or `write` |
| `tool-key: pass: … but [linear] mcp is off, so this machine configures no session with it …` | the host accepted the stored key, but this machine configures no session with it: `readonly` or `write` is what makes it worth storing |
| `tool-key: unknown: no linear key is stored on this machine; the operator runs …` | nothing is stored, so nothing was probed — the same sentence a session's tool call gets as a 503, naming `holosmith key set linear` as the fix |
| `tool-key: unknown: … this is not a verdict about the key` | the key was not measured: no network, no `openssl`, a host that closed or stopped mid-answer, or a status that says nothing about a key (a 404, a 5xx) |
| `tool-key: fail: the stored linear key is refused: POST /mcp on mcp.linear.app answered 401, …` | the key is wrong or has been revoked, and a new one is the fix |

Only the last one changes `doctor`'s exit code. Everything that could not measure the key is an `unknown` on
purpose: "could not measure" is not "measured a bad key", and a machine with no route to a tool's host is a machine
that runs sessions.

## What `doctor --full` says about the configuration

One `linear` line, which is the other half of the same credential and a different question: not "does the stored key
still answer" but "does this machine's Linear configuration have anything to spend". It reads the config and the store
and nothing else — no daemon, no `openssl`, no network — so a host with no route to Linear still gets an answer.

| Line | What it means |
| --- | --- |
| `linear: pass: [linear] mcp is readonly, so every session's agent is pointed at http://mcp-proxy:8090/linear/mcp/readonly, and a linear key is stored …` | a key is there for the mode a session is configured with; whether it still answers is the `tool-key` line's verdict |
| `linear: fail: [linear] mcp is readonly, so every session's agent is pointed at … and no linear key is stored: every call there answers 503 …` | the machine is configured to give sessions Linear and has nothing to spend — `holosmith key set linear` is the fix, and the session is not stopped: it sees a failed tool call and goes on |
| `linear: unknown: [linear] mcp is off, so this machine configures no session with Linear …` | nothing is configured, so there is no verdict: `readonly` or `write` is what configures one |
| `linear: unknown: … the key store at … could not be read …` | the store is unreadable, and `tool-key`'s own `fail` is where that is reported — one cause, one failure |

The line is `--full`'s and asks nothing of the network: the mode and the store are what it reads, and the key's validity
is the `tool-key` line's measurement rather than a second probe (ADR-0157).

The probe reads its answer under its own 15-second deadline, not the 120 a session's forward waits for its first
byte: a forward may stream for the life of a session, and a `--full` run is an operator's check. So a host that
accepts the connection and then goes quiet is an `unknown` line, never a hang.

`--quick` asks neither question: neither a refused tool key nor a mode with no key is a requirement for serving, and a
session whose Linear tools fail runs everything else.

## What `key revoke linear` does to a running session

The next tool call gets a `503` whose body names the command that stores a key — `no linear key is stored on this
machine; the operator runs holosmith key set linear` — and no request reaches Linear. The session is not restarted,
stopped or marked `error`: the agent sees a failed tool call and goes on. `doctor --full` turns that same line into
`tool-key: unknown` with the same sentence, so the report and the session's refusal are one statement about one
machine.

## The proxy's log line

```bash
docker compose logs --tail 100 mcp-proxy
```

One line per request, at `info`, whose fields are the session it is attributed to, the tool, the host, the status and
the bytes each way:

```
INFO holosmith::mcpproxy: the MCP proxy answered a request session=1a2b3c4d5e6f7a8b tool=linear \
  host=mcp.linear.app status=forwarded bytes_up=46 bytes_down=2048
```

(`docker compose logs` prints it on one line, in front of a timestamp; the backslash above is this page's line break.
The fixed container name is `mcp-proxy`, so `docker logs mcp-proxy` also reads it.)

A refused request is one line too, with `status=no-tool-key`, `status=bad-key`, `status=unknown-endpoint` or
`status=store` in place of `forwarded` and `session=-` when the request never reached a session's key. A `502` in a
session's tool call is `status=upstream` or `status=no-openssl` here, named by the same sentence the session got.

## Linear's own side

The key is created and revoked in the workspace's security settings — **Settings → API → Personal API keys** — not
by Holosmith. Revoke the old one there as the last step of a rotation, after `doctor --full` says `tool-key: pass`
for the new one. A key revoked there comes back `401` through the proxy, which is exactly what the finding reports,
and a key an admin has scoped to nothing comes back `403`.

Nothing in this build tests the workspace's permissions for you: the finding says whether the host accepts the
stored key, and the agent's own tool call is what says whether that key may read the project it is pointed at.

## When the report and the session disagree

`doctor --full` reads the store on the machine it is run on. Run it through the cli service on this one machine, where
the mounted `/var/lib/holosmith/data/secrets` directory is the store the proxies read. `docker compose ps` shows the
`mcp-proxy` service, and `docker compose logs mcp-proxy` is where a forwarded call is attributed to a session.

## Measuring the credential path

Three checks no gate may run, because they need **a real provider key**. Columns and verdicts are covered by the proxies'
unit tests and the gate's proxy cases with no key; the by-hand procedure is below. It needs a daemon and `base_image`, a
git repository under `projects_root`, a data root under `target/`, and `min_free_gb` low enough for the machine.

**Two of the three are not runnable in this build, and saying so is the point.** A session's terminal has an input
channel — one WebSocket per pane — and there is no prompt route behind it: the agent's calls are what spend a provider
key, and they happen on the terminal Holosmith hands it. V3's end-to-end and V5's "real turn" both needed a prompt and a
transcript, and neither exists (ADR-0147).

- **Never put the key on argv**: `… holosmith key set <provider>` reads it from **stdin**; through the cli service pipe
  it as `printf '%s' '<key>' | docker compose --profile cli run --rm -T cli holosmith key set <provider>`.
- **V3** — **the half that runs today reads the container, not the agent.** `docker inspect s_<id>` must show no
  provider key in the environment, and the `pi-home` must carry the dummy. That is a fact about the credential path and
  needs no turn. The end-to-end half — a prompt, a transcript read back — no longer exists: there is no prompt route and
  no transcript (ADR-0147), and the agent's own calls are what spend the key, on the terminal Holosmith hands it.
- **V4** — the bundled catalog, asked of the image's pi in a container of its own:
  `docker run --rm --network none --entrypoint pi <base_image> --version` answers the pi version
  `compose.yaml`'s `x-build-args` pins, which is what the launch's version assertion reads. (What this used to be —
  `printf '{"type":"get_available_models","id":"m1"}\n' | docker exec -i s_<id> pi --mode rpc --no-session` — described a
  session's process, and a session's process is now pi on a terminal: there is no RPC mode to ask. The session's own
  screen is the terminal, and the record mapping's fixtures went with the mapping (ADR-0147).)
- **V5** — `docker compose logs key-proxy` (or `docker logs key-proxy`) names the session for a real turn
  (`session=<id> … status=forwarded`). Put a competing value where precedence says it wins
  (`<data>/sessions/<id>/pi-home/auth.json`) and the proxy logs `status=bad-key` with `session=-`; remove it and the
  turn works again. The provider's environment variable is the **weakest** source and does not displace the `models.json`
  key — which is why the seeded `pi-home` carries no `auth.json` and the container environment no provider key. **The
  "real turn" half is gone with the prompt route**, so what runs today is the precedence one — the competing `auth.json`
  and the proxy's `bad-key` line, which a `docker exec`'d or restarted container's own first request produces.

Two failure signatures worth recognising first: a `502 the provider closed the connection before answering` means the
forwarded request declared a `Content-Length` it did not carry, and `401 … session=- … status=bad-key` for a session
that exists means the proxy is reading a `keys.toml` from before the create — a file mount rather than the directory.

## The stored tool key: the by-hand procedure

The tool table is a second credential (ADR-0098), spent by `mcp-proxy` (ADR-0099), and **measured** by `doctor --full`'s
`tool-key` finding (ADR-0101). A rotation is `printf '%s' '<new key>' | docker compose --profile cli run --rm -T cli
holosmith key set linear` and needs no restart — the proxy loads the store per request and mounts the directory — and
this is the end-to-end that proves the new key is one Linear accepts. It needs a real key from the workspace's security
settings, the internet, a daemon and a session whose `[linear] mcp` is not `off`:

- inside the session's container, `pi mcp list` shows the **`holosmith-linear`** server, and one `list_projects` tool
  call answers;
- `docker compose logs --tail 100 mcp-proxy` shows the call attributed to it — `session=<id> tool=linear
  host=mcp.linear.app status=forwarded` (the fixed container name is `mcp-proxy`);
- `docker compose --profile cli run --rm cli holosmith doctor --full` shows `tool-key: pass` for the key, and the same
  line turns `fail` on a key revoked in the workspace's settings.

The machine's own configuration is the other half of the same credential, and `doctor --full` prints it as one
`linear` line (ADR-0157): `fail` when `[linear] mcp` is `readonly` or `write` with no key stored — the session's tool
call answers `503` and goes on — and `pass` or `unknown` otherwise, with the key's validity left to `tool-key`.

What the gate measures instead, with **no key and no internet**: `scripts/verify.sh`'s `case_doctor_tool_key` runs the
artifact against a stand-in `openssl` on `PATH` and asserts the findings — `unknown` with no key stored, `fail` for a
`401`, `pass` for a `200`, `linear: fail` for a configured mode with no key, `linear: pass` with one — plus that
`--quick` says nothing about either, and that the `linear` line starts no TLS client at all (the stand-in counts its
`s_client` calls). The layers under that are split by what each can see: `doctor`'s own unit tests pin the sentences,
`tests/doctor.rs` drives the report's shape over a store it wrote with no socket, and `mcpproxy`'s and `relay`'s unit
tests pin the probe's bytes and the one `openssl s_client` argument list.
