# Egress: what a session may reach

Read this when an agent cannot install packages, or before you widen what sessions can reach.
[Back to README](../README.md).

**A session has no Internet by default.** `[egress] allow = []` means the agent reaches its provider through the key
proxy, Linear through the MCP proxy while `[linear] mcp` configures one, pinned build sources through `pinned-proxy`,
and nothing else. It does not mean a build fails: the toolchain is in the project's image (rustc, cargo, rustfmt, clippy
and the musl cross linker are part of this repository's project image) and so are the crates `Cargo.lock` names and the
web app's packages, so `cargo build --locked` and `npm ci` need no flag and no network. What an empty list blocks is a
crate or a package the image does not carry — a new dependency, or another project's. Add the hosts a project needs in
`/var/lib/holosmith/config.toml`, then restart the egress proxy from the checkout:

```toml
[egress]
allow = ["crates.io", "index.crates.io", "static.crates.io", "registry.npmjs.org", "github.com"]
```

```bash
docker compose restart egress-proxy
```

A new session then sees the updated allow-list; an existing session's egress proxy answers with the rules the restarted
service loaded.

- **A session can also be opened with Internet access for one turn of work**: the new-session form's Internet access
  toggle starts from `network_default`, which is `false` by default, and ticking it is enough for a session that needs
  a crate or a package the image does not carry.
- **Provider traffic does not use this list.** It goes through the key proxy, which is why no provider host belongs in
  `allow`. A tool's host (`mcp.linear.app`) needs no entry either: the MCP proxy reaches it over its own TLS
  connection, and the attach follows `[linear] mcp` rather than this list or the Internet-access checkbox — so a
  **network-off session reads and writes Linear** through that one proxy, and still reaches no Internet (ADR-0099,
  ADR-0157). The exception is narrow on purpose: one container, one host, the endpoints a constant table names, and the
  real key spent by the proxy and never in a session mount.
- **Only allow-listed HTTPS is proxied.** The route out is the fixed `egress-proxy` Compose service (CONNECT/443, fixed
  `egress` network); anything else is refused inside the session's own `--internal` network. The four session proxy
  services (`egress-proxy`, `key-proxy`, `mcp-proxy`, `pinned-proxy`) are long-lived Compose services; the broker
  attaches the existing containers to a session network and never starts or replaces them. `tls-proxy` is not one of
  them: it is the **TLS proxy** and is neither on the `egress` network nor attached to any session network, so it
  changes nothing about session egress (ADR-0213).

## Pinned sources for an inner Docker daemon

A Sysbox session's inner `dockerd` fetches pinned build inputs through a separate narrow proxy, the fixed
`pinned-proxy` Compose service, not through the egress allow-list above. Its host set is fixed at compile time in
`pins/pinned-hosts.txt`: the Debian, Docker and Alpine package mirrors, npm's registry, musl.cc, Rust's toolchain and
crates hosts, and the digest-pinned OCI registry and layer hosts (Docker Hub and GHCR). It accepts HTTPS `CONNECT` on
port 443 and plain `GET http://` requests on port 80, refuses every other destination and every private/loopback
address, and has no config key — `[egress] allow` neither widens nor narrows it. The broker attaches `pinned-proxy` to
every session's `--internal` network under the alias `pinned-proxy` on port 3129, even when the session's
Internet-access checkbox is off. `session-init` points the inner `dockerd`, the Docker CLI, apt and npm at that alias
before the session starts, so inner builds can fetch their pinned inputs without giving the session general Internet
access (ADR-0199).
