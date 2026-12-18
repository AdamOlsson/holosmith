# The pinned-source proxy is a fixed narrow route for an inner Docker daemon

A Sysbox session's `agents_<id>` network is `--internal`, so its inner Docker daemon has no route out. A project
recipe that installs a toolchain or package set at image-build time needs a way to fetch pinned inputs from a few
known source families without opening general Internet access or asking the operator to maintain another allow-list
in config. `hs_pinned` (`holosmith-proxy pinned`) is that route.

## D1 — The allow-list is a pin file, not configuration

`pins/pinned-hosts.txt` is the one source of the fixed hosts: the Debian, Docker and Alpine mirrors, npm's registry,
musl.cc, Rust's pinned toolchain and crates hosts, and the digest-pinned OCI registry and layer hosts (Docker Hub
and GHCR). The list is embedded in `holosmith-core` at compile time and read by both the proxy and the tests. No
machine config key and no project file can add a host. A host is matched **exactly** (lowercased, no trailing root
dot): no suffix or wildcard rule, because a suffix is a wildcard under another name. `holosmith proxy pinned` has a
`--allow-host` flag to narrow or test the list on the wire, but it can only select hosts already in the pin file: a
host outside `pins/pinned-hosts.txt` is refused at startup, and the container the broker starts passes no allow-list
argument and gets the compiled pins.

## D2 — Only HTTP proxy forms Docker and package managers use

The proxy accepts `CONNECT host:443` (opaque HTTPS tunnels) and absolute-form `GET http://host[:80]/...` (plain
`apt`), refusing anything else: other ports, `https://` absolute targets, malformed heads, and any target authority
with userinfo. Every resolved address is checked against the same private/loopback/link-local rules as the egress
proxy, so a pinned name that resolves into the machine is refused before any connection even when it is listed.

## D3 — One container on the egress network, joined to every session network

`hs_pinned` is a machine-level container built from the same minimal `holosmith-proxy` image as the other proxies,
started with `--cap-drop ALL`, `no-new-privileges`, no host mounts, and no credentials. It attaches to the machine's
non-internal `egress` network so it has an Internet path, and listens at `0.0.0.0:3129`. Each session's
`agents_<id>` network is internal; the broker joins `hs_pinned` to it under the alias `pinned-proxy`. That is the
network choice rather than a second bridge: the session gains a route only to the proxy container, never directly
out, and the proxy itself reaches only the fixed pinned hosts. The attach is performed on create, resume and removed
with the network's other proxy detachments; it is independent of the Internet-access checkbox because pinned source
fetches are not general Internet access.

## D4 — `session-init` configures the inner daemon and the package managers

The session container carries `HOLOSMITH_SESSION_PINNED_PROXY=http://pinned-proxy:3129`. Before starting the inner
`dockerd`, `session-init` writes the Docker CLI proxy config at `DOCKER_CONFIG/config.json`, the apt proxy config at
`/etc/apt/apt.conf.d/99holosmith-pinned-proxy`, and the global npm config at `/usr/local/etc/npmrc` (where the
node base image's npm looks, `npm config get globalconfig`), and starts `dockerd` with
`HTTP_PROXY`/`HTTPS_PROXY`/`http_proxy`/`https_proxy` pointing at the pinned proxy and `NO_PROXY`/`no_proxy` covering
loopback and the existing proxy aliases. Builds therefore pull and run commands only through `hs_pinned`; the
session's own `HTTPS_PROXY` remains the egress proxy for the agent, so the checkbox still governs the agent's general
egress while the inner daemon stays on the fixed pinned route. The Docker CLI shim overrides those six session proxy
variables on every invocation's CLI child with the session's resolved pinned-proxy URL and no-proxy list, so nested
builds and their registry metadata fetches use `hs_pinned` while the agent's shell keeps its egress proxy.

## D5 — A gate case and a unit seam prove both halves

The proxy policy is a pure `Rules`/`address` layer with a `Network` adapter seam, so unit tests run a local stand-in
HTTP/CONNECT server with a fake resolver and prove allow/deny, address checks and both transports with no Internet.
The gate boots the artifact's `proxy pinned` mode without a daemon for refusals and the fixed pin count, and the
daemon cases assert `hs_pinned` is running hardened with no secrets, refuses an unlisted host, allows a pinned host
through the policy, is attached to a session network under `pinned-proxy`, and that the session still reaches no
general Internet directly.
