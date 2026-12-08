# The MCP proxy is joined by the file, and a configured machine with no key is a failure

A session whose row says `network = false` could not reach Linear. Everything the call needed already existed — the
proxy (`hs_mcp`, `proxy mcp`), the route table (`key::TOOLS`), the shared relay, and the `pi-home/mcp.json` writer that
`[linear] mcp` drives (ADR-0099, ADR-0100) — and one join was wrong: `DockerBackend::apply_proxy` gave `hs_mcp` the
**egress proxy's condition**, so the alias a session's own `mcp.json` names did not resolve on a network-off session's
network at all. A machine could store a key, configure `write`, write the file on every start, and hand the agent a
server that could not resolve.

The operator's answer is that a network-off session may read and write Linear **as long as it goes through the proxy
and nothing else**. The egress allow-list stays the checkbox, and the exception is a narrow one: one container, one
host, the endpoints of a constant table, and the real key spent by the proxy and never in a session mount — the same
class of exception `hs_key` already is (ADR-0046).

## D1 — the join follows the file, not the checkbox

`LinearMcp::configures()` is now the one answer, and it has two readers: `mcpproxy::client_config` writes a session's
`mcp.json` for a mode that configures one and removes it for a mode that does not, and
`DockerBackend::apply_mcp_proxy` joins `hs_mcp` by the same word. `[linear] mcp != off` is joined; `off` is left off.

That is strictly narrower than "Internet". The egress proxy is still the checkbox's — `apply_egress_proxy` reads
`session.network` byte for byte, which is ADR-0046 unchanged — and `hs_key` is still unconditional. What a session
gains is one alias on its own `--internal` network, answering a path table whose first segment is a fixed tool id and
whose rest must be one of that row's endpoints: a request cannot name a host, a port or a path the table does not
carry (ADR-0045). Nothing else outside the session's network becomes reachable, and the boot still measures that the
egress proxy's and the MCP proxy's aliases do not answer on a network nothing is joined to (`selftest::PROXY_TARGETS`).

**`Proxy` retires with the parameterisation.** One conditional consumer would have left a struct of one caller, so
`apply_proxy(session, Proxy)` becomes two functions named for their conditions:
`apply_egress_proxy(session)` keeps `session.network`, and `apply_mcp_proxy(session)` reads the file's mode. Both go
through one private `set_join` for the `docker network connect --alias`/`disconnect` pair, so the alias stays one
spelling, and each logs its own sentences. Both join sites are converted — the network step's and `resume`'s — because
a resume that kept the old rule would come back with the previous topology.

**The leave arm is load-bearing.** A session's network survives a stop, so a resume after `write → off` has to detach
the join the previous start made, and a resume after `off → write` has to make it. Teardown needs nothing new:
`remove_network` already detaches `hs_mcp`.

## D2 — the machine says when it is configured with nothing to spend

A second, failing `doctor --full` finding would have made `scripts/deploy.sh`'s `full` phase refuse a machine that
serves, because that phase reads `doctor`'s exit code as the verdict except for one name. So the check and the
exemption are one decision.

`Check::Linear`, word `linear`, **`--full` only**, one line, answering a different question from `tool-key`'s: not "does
the stored credential still answer" but "does this machine's Linear configuration have anything to spend". It is a pure
function of the config and the store — no daemon, no `openssl`, no network, no runtime — because a line that probed a
host would be `tool-key`'s second copy and two sentences that could disagree.

| state | outcome |
| --- | --- |
| `[linear] mcp` is `off` | **unknown** — nothing is configured, so there is no verdict; the line names `readonly`/`write` as what configures one |
| configured, no key stored | **fail** — the mode, the endpoint every session's agent is pointed at, the proxy's own 503 naming `holosmith key set linear`, that the session is not marked `error` and goes on, and that a **network-off** session reaches this proxy |
| configured, key stored | **pass** — the mode and the endpoint, and the key's validity stated as `tool-key`'s deferral |
| the store cannot be read | **unknown** — naming the path and deferring to `tool-key`'s own `fail`: one cause, one failure |
| `role = "hub"` | **unknown** — a hub runs no sessions, so it configures none with Linear |

**The missing key is a failure and not an unknown**, which is the one arm worth arguing. An unknown is for a check that
produced no verdict; nothing here is unmeasured. The mode is a value in the config, the key's absence a value in the
store, and a machine told to configure a session with Linear and given nothing to spend is a machine doing something it
cannot do. It refuses no boot — `--quick` asks neither this question nor `tool-key`'s — and the deploy records it rather
than refusing it, for ADR-0101 D2's reason: the fix is `holosmith key set linear`, and re-deploying is not.

`scripts/deploy.sh`'s filter becomes a **name list** (`tool-key linear`) in one variable both the filter and the remark
read, and the remark picks the first exempt `fail:` **with its own name**, because the two are two different
credentials: a stored key a workspace refused, and a configuration with no key at all. A green line saying "a stored
key" over the second would name a value the machine never held.

## The accepted cost, as a measurement rather than an assumption

`relay::MAX_CONNECTIONS` (64) is now shared by **every** session's Linear calls, not only the Internet-enabled ones, and
a `GET` event stream holds a slot for as long as the server holds it. Nothing has measured whether Linear offers such a
stream or for how long; what bounds the cost is that number and `relay::FIRST_BYTE_TIMEOUT`, and a lost slot is one
tool call waiting for another, never a model call. Raising the number is not part of this decision.

## What was refused

- **A per-session override of the mode** (forcing `readonly` for network-off sessions). The mode stays machine-wide:
  it is the operator's answer to "does this machine spend a Linear key", and a per-session copy of it would be a second
  place to look for why a session's Linear tools are not what was configured.
- **Raising `relay::MAX_CONNECTIONS`.**
- **A `linear` finding that probes the host.** The key's validity is `tool-key`'s measurement; a second probe would be a
  second TLS client on a report a deploy's health step waits on.

## What pins it

`config`'s unit tests pin `configures()` against the three words. `mcpproxy`'s pin that `client_config` answers `off`
with no document and that `url(mode)` is the address the document carries — one function, so the sentence `doctor`
prints and the file a session reads name one address. `doctor`'s pin the five arms and the hub reason, including that a
hub does not read a store it was given an unreadable copy of; `tests/doctor.rs` pins the report's shape — `--quick`
prints neither `tool-key` nor `linear`, `--full` asks once, and an unreadable store is one failure and one unknown.
`scripts/verify.sh`'s `case_doctor_tool_key` runs the artifact over a configured machine with no key and with one, and
counts the stand-in `openssl`'s calls to prove the new line makes no request; `case_internet_toggle` measures the two
real networks — `mcp connected` on the off session's, the egress proxy still silent on it — the file's own endpoint, and
the endpoint counts after a kill and a resume (**3** for the off session while `hs_mcp` runs, **2** on a machine whose
proxy image is not built, **4** for the on one); `case_deploy_install` keeps the `full` phase green on a machine with
neither exempt finding.

**Not measured here:** that a real network-off session's `pi mcp list` answers `connected`, and that a `list_projects`
call answers this workspace's project. Both need a real Linear key and pi in a container; they are the by-hand demo
`AGENTS.md` records.
