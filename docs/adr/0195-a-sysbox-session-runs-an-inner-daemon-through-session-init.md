# A Sysbox session runs an inner daemon through `session-init`

> **Amended by ADR-0200.** With the inner daemon answering `docker info`, the gate detects the working daemon and runs
> the full verification in the session; prompts and docs state that, the recipe guidance (Docker Engine, no
> `ENTRYPOINT`), and the absence of a host socket or `ssh`.

The runtime and device catalogues let a project request a logical runtime that the machine maps to a host Docker
runtime. A project whose recipe installs Docker Engine needs its sessions to run inside Sysbox (`sysbox-runc`), where
the container has a user namespace and can start an inner daemon without the outer container being privileged. The
agent must still own the host worktree and must not be root.

## D1 — The outer container is root-in-userns only long enough to start the daemon

A session whose resolved host runtime is `sysbox-runc` launches with `--runtime sysbox-runc` and `--user 0:0`, still
with `--cap-drop ALL`, `no-new-privileges`, resource limits and no `--privileged` flag. Every other runtime keeps the
existing shape: the helper runs directly as the data-root owner. `holosmith-core` carries the launch choice so the
broker composes it from the shared `SessionShape` rather than spelling a second argument list.

`holosmith-session session-init -- <pty/pi command>` (and the same helper subcommand on the mounted `holosmith` CLI)
spawns `dockerd` with a session-local socket, waits for the socket to answer, changes its owner to the host worktree
uid/gid and its mode to `0660`, then `exec`s the pty/pi command with that uid and gid through `setpriv --clear-groups`
(when dropping from root-in-userns) so the agent does not retain the root process's supplementary group 0. Because the
command is `exec`ed, the container's main process carries the agent's exit status and signals unchanged, while
`dockerd` remains the only root process inside the user namespace. The target identity comes from the session
environment when present and otherwise from the owner of `/work`.

## D2 — Docker storage is the session's, and the socket never comes from the host

The broker binds `<data_root>/sessions/<id>/docker` at `/var/lib/docker` for a Sysbox session and creates that host
directory before the container. The inner daemon's socket is at `/var/run/docker.sock` inside the session only; no
host socket, SSH material or home directory is mounted. A session still joins its own `agents_<id>` internal network
and its proxies. Because the inner daemon can leave host-root-owned files in that directory, delete and the startup
reconcile remove it through the broker's trusted helper container (`RemoveSessionStorage`, a network-free
root-in-userns-with-only-`DAC_OVERRIDE` `rm -rf /cleanup/docker` over the session directory) before the controller
removes the rest of the session directory. Worktree ownership adoption and quota accounting build on this seam
(ADR-0196).

## D3 — The Docker CLI shim defaults nested containers to the worktree uid

The repository's session recipe installs Docker Engine, CLI, containerd, buildx and compose from Docker's Debian apt
repository, pinned to exact package versions, rather than the distribution's older package. It also installs
`/usr/local/bin/docker`, a small shell shim that delegates to the mounted session helper when
`HOLOSMITH_SESSION_HELPER` is present. `holosmith-session docker-shim` (or a `docker` argv0 symlink) rewrites only
`run`, `create` and `exec`, inserting `--user <uid>:<gid>` when the caller named no `--user`/`-u`, then `exec`s the real
`/usr/bin/docker` so its argv, exit status and signals are the real CLI's. Other commands' arguments pass through
untouched; every invocation overrides the six session proxy variables (`HTTP_PROXY`, `HTTPS_PROXY`, `http_proxy`,
`https_proxy`, `NO_PROXY`, `no_proxy`) on the CLI child's environment with the session's resolved pinned-proxy URL
and no-proxy list, while the agent's shell keeps its own egress environment. The override is on the CLI child because
BuildKit resolves registry metadata and tokens through the proxy environment that child inherits, not through
`DOCKER_CONFIG/config.json` or the daemon's own environment.

The recipe keeps no `ENTRYPOINT` and leaves its final `USER node`; the broker's launch line is still the pty/helper
command, wrapped by `session-init` only for Sysbox sessions. A plain `runc` session keeps its previous launch command.
Sessions default the Docker CLI to BuildKit (`session-init` sets `DOCKER_BUILDKIT=1`) because BuildKit uses the
pinned proxy in the CLI child's overridden environment; `DOCKER_BUILDKIT=0` remains the explicit classic-builder
fallback.
