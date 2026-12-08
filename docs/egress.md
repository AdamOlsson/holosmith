# Egress: what a session may reach

Read this when an agent cannot install packages, or before you widen what sessions can reach.
[Back to README](../README.md).

**A session has no Internet by default.** `[egress] allow = []` means the agent reaches its provider through the key
proxy, and Linear through the MCP proxy while `[linear] mcp` configures one, and nothing else. It does not mean a build fails: the toolchain is in the image (rustc, cargo, rustfmt, clippy and
the musl cross linker are part of the fixed set) and so are the crates `Cargo.lock` names and the web app's packages,
so `cargo build --locked` and `npm ci` need no flag and no network. What an empty list blocks is a crate or a package
the image does not carry — a new dependency, or another project's. Add the hosts a project needs in
`holosmith config edit`, then restart:

```toml
[egress]
allow = ["crates.io", "index.crates.io", "static.crates.io", "registry.npmjs.org", "github.com"]
```

```bash
systemctl --user restart holosmith
```

- **A session can also be opened with Internet access for one turn of work**: the new-session form's Internet access
  toggle starts from `network_default`, which is `false` by default, and ticking it is enough for a session that needs
  a crate or a package the image does not carry.
- **Provider traffic does not use this list.** It goes through the key proxy, which is why no provider host belongs in
  `allow`. A tool's host (`mcp.linear.app`) needs no entry either: the MCP proxy reaches it over its own TLS
  connection, and the join follows `[linear] mcp` rather than this list or the Internet-access checkbox — so a
  **network-off session reads and writes Linear** through that one proxy, and still reaches no Internet (ADR-0099,
  ADR-0157). The exception is narrow on purpose: one container, one host, the endpoints a constant table names, and the
  real key spent by the proxy and never in a session mount.
- **Only allow-listed HTTPS is proxied.** The route out is the egress proxy (CONNECT/443); anything else is refused
  inside the session's own `--internal` network.
