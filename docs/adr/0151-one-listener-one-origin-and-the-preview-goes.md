# One listener, one origin, and the preview goes

**Supersedes ADR-0051.** The preview listener was a second HTTP listener with its own origin: a session's dev server
was reachable at `/<host>/<id>/*` on another port, under another host name, with three config keys per machine and a
column on the registry row so a hub could forward to a peer's. ADR-0150 took the app's link to it, which left a port, an
origin, a column and a hop that nothing in the product pointed at. This deletes all four: Holosmith is one listener, one
origin, one port.

**Amended by ADR-0213:** that one listener is the one **control listener**: the controller still binds only
`control_listen` and serves one origin and one port. The **TLS proxy** (`tls-proxy`) is a separate fixed Compose
service that terminates HTTPS on the `tailscale0` IPv4 address on port 443 and forwards to the configured loopback
control listener; it adds no second controller listener, route or origin.

## What goes, and why each piece had no reader left

- **The three keys** — `preview_listen`, `preview_origin`, `preview_upstream_port` — with their schema rows, setters,
  defaults, and the two semantic rules that compared them with the control listener and origin. `preview_upstream_port`
  was also the only reason a session's container carried `HS_PREVIEW_PORT`: with no listener dialling that port, telling
  the container a number would be a promise nothing keeps.
- **The listener** — `crates/holosmith/src/preview.rs`, the `/<host>/<id>/*` route with its `Origin` check (ADR-0051's
  one rule), its byte tunnel and its own `warn` when its bind failed. The banner loses its `preview_listen` line, which
  is the one banner change here: seven lines, not eight.
- **The wire** — `preview_origin` as `/api/health`'s fifth key, `Host::preview` on a registry row, and the hub's preview
  hop inside `preview.rs`'s `peer` arm. `tunnel::Tunnel` loses `Preview` and `Forward` with its last two callers, so
  the mechanism module now has one: the egress proxy's.
- **The gate** — `case_preview` in both halves, the `preview_fetch` helper, the pinned preview port `case_forward`,
  `case_computers` and `case_machine_trust` each asked for, the `preview` arms of each, and `ensure_preview_listen`.
- **The deploy tree** — the three keys `scripts/deploy/config.toml.in` rendered, and the free-port dance
  `scripts/smoke.sh` ran for a listener that no longer binds.

## D1 — A config that still names the keys is refused, and `docs/config.md` names the answer

The config structs are `deny_unknown_fields`, so this was a decision rather than a discovery: either refuse the three
keys with a sentence about the removal, or accept and ignore them for one release.

**Refused.** The tree already has this rule and it is older than this ADR: a key the file used to document and no longer
does is refused by name — `config.toml:1:1: preview_listen: unknown key` — and `docs/config.md`'s **Keys that are gone**
table is where a search for the name finds the answer (`max_session_tokens`, `abort_grace`, `history_window` and
`agent_image` are the rows that got there the same way). Accepting and ignoring would be a second, weaker rule for one
release: a machine whose file names a key that does nothing would keep the key, the operator would keep believing it
does something, and the release after this one would break the file anyway.

**The consequence, stated rather than discovered:** an upgrade of a machine whose config still carries the three keys
fails its preflight phase, because `scripts/deploy.sh`'s preflight is `doctor --quick --deploy`, which loads the file
and refuses a problem in it before any phase that would write anything runs. That is the same refusal an operator
meets from `holosmith config show` by hand, with the same sentence, and the repair is one edit: delete the three
lines. A deploy that silently dropped them would be the "silent fallback" ADR-0006 forbids.

**Rejected: accepting the keys and ignoring them for one release.** It needs a special case in the schema walk (the
table of known keys is the whole contract, and a key that is accepted but unread is a lie about the machine), it leaves
the lie in place for a release, and it does not save the operator the edit — it only postpones it.

## D2 — The `hosts.preview` column stays, and nothing writes it

Migrations are forward-only, and `docs/schema/previous.sql` is the **previous release's** schema, compared as a subset
by `tests/schema_previous.rs`. Dropping the column is therefore a `contract_` migration plus a `scripts/schema-snapshot.sh`
refresh, and the snapshot may only be refreshed at release time from the release being left — which does not exist while
this change is being written. A `contract_` migration now would fail the contract test against a snapshot that still
lists the column.

So the column stays: `hosts` keeps `preview TEXT`, `HostRepository` neither writes nor reads it, and a row that still
holds an origin from an earlier release keeps it harmlessly. What this costs is one nullable column on a table with one
row per machine, and what it buys is that this release's schema is the previous one's plus nothing.

**Rejected: dropping it now.** It cannot be done without editing `docs/schema/previous.sql` to make the contract test
pass, and a snapshot edited to fit the change it is supposed to be measuring is not a measurement.

## D3 — Nothing promises a reachable dev server

With no listener, no route and no forwarded hop, a port a session's own process listens on is reachable the way it would
be without Holosmith: not at all from outside its container. Every sentence that promised otherwise goes rather than
being hedged — `docs/architecture.md`'s "a dev server the agent starts is served by the preview listener", the three
`docs/config.md` rows (now **Gone** rows), `docs/remote-access.md`'s second port and firewall note, `docs/hub.md`'s
"forwards API and preview requests", `GLOSSARY.md`'s **Preview listener**, **Preview origin** and **Preview forwarding**
entries, and `AGENTS.md`'s "two listeners" invariant, which becomes one.

If a session's dev server should be reachable again, that is an issue about the **control** listener — one origin, one
port, a path it owns — and not a footnote here. Nothing in this change is a step toward it: the code that would have to
be written is new, not the code that was deleted.

## Consequences

- **`/api/health` is six keys**, and `preview_origin` is the second to leave it after `application_server_key`
  (ADR-0147). `Answer` names neither, so a peer one release behind still parses: a payload carrying the old key is
  read, and the key is ignored.
- **`hosts` rows are six fields** on the wire: `name`, `url`, `reach`, `version`, `last_error`, `last_checked_at`.
  `web/src/main.ts`'s `HostRow` loses `preview` in the same change — the client's mirror of a payload is part of the
  payload.
- **`tunnel.rs` serves one caller.** `pump_both` loses its `Tunnel` argument, and the `debug` line each direction
  leaves carries the egress proxy's target: a mechanism with one caller does not need a name to tell two apart.
- **`doctor`'s `ports` check is one finding**, not two: the control port, free before a start or held by this machine's
  own `serve` after one.
- **The gate loses `case_preview` and its helper, with every assertion they carried**, and its `proxies` group loses
  one case. `case_forward` keeps the session API's four refusals, the byte-for-byte row, the event stream and the
  mid-stream death; what it no longer measures is a container's dev server through two listeners.
- **ADR-0074 loses its preview arm** (D1's table, D5's measured origin, the hop), **ADR-0075 loses its second hop**
  (machine trust is one decision with one listener's spelling), and **ADR-0076 loses D4** with the link ADR-0150 already
  retired.
