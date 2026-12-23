# HTTPS terminates in the Compose TLS proxy

The control listener stays on loopback HTTP (`127.0.0.1:8080`), and the one non-loopback listener is a fixed
Compose service, `tls-proxy`, running Caddy from a pinned builder image in `compose.yaml`'s `x-build-args`. It
serves HTTPS on the non-zero port named by `control_origin` of the `tailscale0` IPv4 address only, forwards to the
configured loopback `control_listen` (default `127.0.0.1:8080`), uses Caddy's internal CA exposed at
`<data_root>/tls/root.crt`, and fails closed when the tailnet interface, a single tailnet IPv4 address, an `https://`
`control_origin` on a valid non-zero port, or a non-loopback or port-0 `control_listen` is absent.

## D1 — One TLS listener, fixed and owned by the stack

`controller` keeps its single `control_listen` on loopback and never learns TLS. The only supported external
listener is the fixed `tls-proxy` Compose service (`holosmith-tls:local`, built from the root Dockerfile's `tls`
target), on the host network as `HOLOSMITH_UID:HOLOSMITH_GID`. It is not one of the four session **proxy services**
and is not attached to the `egress` network or to any session network; the broker never attaches it. `owner`
hardening is not extended with an implicit `Tailscale-User-Login`: `tls-proxy` injects no header, and tailnet ACLs
remain the access rule.

The root `Dockerfile` copies `holosmith-proxy` and Caddy's static binary into an Alpine runtime with CA certificates
and `iproute2`, with no `libcap` package and no `setcap` file capability. The Compose service uses `cap_drop: [ALL]`,
no `cap_add`, and `no-new-privileges:true`. Because the origin names an unprivileged port (such as 8080), the
non-root process binds it with `CapEff=0` and `CapAmb=0`; no file capability or ambient capability is needed, and
`no-new-privileges` stays enforced. A port below the host's unprivileged floor would fail to bind rather than gain a
capability. `tls-proxy` mounts `/var/lib/holosmith` read-write (for a configurable `data_root` under it) and
`config.toml` read-only with `create_host_path: false`. Although that root mount includes `data/secrets`, the TLS
proxy reads only `config.toml` and writes `<data_root>/tls`; a `data_root` outside `/var/lib/holosmith` already
requires Compose mount changes across services. It has no healthcheck and relies on `restart: unless-stopped`; no
updater change is made, and its state and CA under `<data_root>/tls` survive a recreated container or a stack update.

## D2 — Hostname and port come from `control_origin`

The site hostname and listening port are the host and port of the existing `control_origin`; no second hostname or
port key is added. `holosmith proxy tls` refuses an origin that is not `https://`, names an invalid port or port 0,
or has an unsafe host before running `ip` or writing any state. A default HTTPS origin without an explicit port is
port 443; any other valid non-zero port is rendered as `https://<host>:<port>` in the Caddy site address.
`allowed_hosts` remains the controller's separate `Host` allow-list, so an operator sets the tailnet name in both
keys. Global config validation is not widened: the default `http://localhost:8080` and local loopback HTTP workflow
remain valid, and only the TLS proxy enforces `https://`. The site address accepts only a DNS/IPv4-shaped host or a
bracketed IPv6 literal.

## D3 — Tailnet-only bind, fail closed, internal CA

The upstream comes from `control_listen` rather than a hardcoded address: the mode refuses a non-loopback address
or port 0 before running `ip` or writing state, so the TLS proxy forwards only to the controller's loopback listener.
`holosmith proxy tls` discovers the single IPv4 address of `tailscale0` by running `ip -4 -o addr show dev
tailscale0`, parses one `inet <addr>/<prefix>` entry, and refuses no output, a failing or absent `ip`, malformed
output or multiple addresses. It never falls back to `0.0.0.0`, loopback or another interface. The rendered Caddyfile
has `admin off`, `auto_https disable_redirects`, `skip_install_trust`, `servers { protocols h1 h2 }`, `tls internal`,
`bind <tailnet IPv4>` and `reverse_proxy <control_listen> { flush_interval -1 }` where `<control_listen>` is the
configured loopback listener (default `127.0.0.1:8080`): it opens no admin port, no port 80 listener and no HTTP/3
UDP socket, leaves Host/Origin forwarding and WebSocket upgrades intact, and streams SSE unbuffered.

Caddy's state lives under `<data_root>/tls` with `XDG_DATA_HOME=<data_root>/tls` and
`XDG_CONFIG_HOME=<data_root>/tls/config`; the **TLS root** is exposed as a **relative** symlink
`<data_root>/tls/root.crt -> caddy/pki/authorities/local/root.crt`, so moving the data root keeps the exposed
certificate and trust intact. The proxy mode prepares `<data_root>/tls` mode 0700, its `config` directory 0700 and an
atomic Caddyfile mode 0600; Caddy's measured state directories are 0700 and its private root/intermediate keys and
certificates 0600. `skip_install_trust` keeps a non-root process from trying to write the system trust store; the
operator installs `root.crt` on devices once. Automatic certificate renewal and the default internal CA stay inside
the persistent data root.

`tls-proxy` depends on Tailscale or Headscale being up and on a tailnet ACL that reaches the node; Headscale works
because the certificate comes from Caddy's internal CA rather than a tailnet-issued certificate. Exposing the machine
to the open Internet or an untrusted LAN is unsupported: the controller stays loopback, and the only external bind is
the tailnet address.

## D4 — Gate coverage

`case_tls_proxy` is a sandbox case over the shipped artifact with the shared stand-in `ip` and `caddy` scripts,
mirroring unit and integration tests for origin, port, `control_listen` and tailnet refusals, the rendered Caddyfile
with the configured upstream and non-default port, state modes, relative root symlink and moving the data root.
`case_compose_stack` builds the seven image targets including `holosmith-tls:local`, asserts the `tls` image
software and absence of a capability file attribute, and starts `tls-proxy` with a generated override that maps the
scratch root and keeps the smoke config's default HTTP `control_origin`, so the service refuses before touching any
tailnet interface or binding its port; its fixed name, host network, uid/gid, dropped-and-unadded capabilities,
security options, mount shape and absence from the project egress network are asserted. `case_tls_proxy_serve`
(daemon tier, skipped without `holosmith-tls:local` and the node test image) starts a node upstream answering
`/echo`, `/ws` and `/sse`, shares its network namespace with the built Caddy image with `cap_drop: [ALL]` and
`no-new-privileges` and no added capability, feeds the node's bridge IPv4 as `tailscale0`, and proves TLS
verification against `root.crt`, Host/Origin including `:8080` and path forwarding, WebSocket 101 and unbuffered
SSE, listening sockets limited to `<node IP>:8080` TCP and the loopback upstream with no wildcard or UDP listener,
measured modes and moved-data-root preservation of the CA root.

## D5 — Rejected alternatives

- **`tailscale serve`**: needs tailnet-issued certificates and fails on Headscale; also leaves the delivery of TLS
  outside Holosmith's image and pin source.
- **Native TLS in the controller**: keeps a second listener and certificate lifecycle in the controller, and still
  would not have a pinned internal CA with a durable exposed root.
- **A fixed port 443**: needs `CAP_NET_BIND_SERVICE` or a host `net.ipv4.ip_unprivileged_port_start` relaxation, and
  Docker does not supply the ambient capability a non-root bind of 443 under `no-new-privileges` needs. Deriving an
  unprivileged port from `control_origin` keeps the zero-capability posture with no host change.
- **Binding `0.0.0.0`**: exposes the machine beyond the tailnet instead of binding only the tailnet IPv4 address,
  which is the opposite of the fail-closed tailnet listener.
- **A public ACME certificate**: needs public reachability and a public name, neither of which a tailnet-only
  Headscale or Tailscale node has; the internal CA works on both.
- **A duplicate hostname or port config key**: derives the site from `control_origin`, which is already the origin a
  browser must send; `allowed_hosts` stays the separate `Host` rule rather than being auto-widened.
- **Root Caddy / automatic system trust-store installation**: writes a trust store no process should own.
  `skip_install_trust` suppresses it, the zero-capability unprivileged service keeps the runtime unprivileged, and
  the operator installs the exposed public root on devices once.
