> **Amended by ADR-0225:** an absent host path now triggers device fallback for sessions rather than refusing them;
> companion devices still refuse. The path remains unseen.

# The broker and cli see the host device tree read-only

Project-owned `[devices]` bindings resolve against the host filesystem from `compose.yaml`'s long-lived containers
(ADR-0216). Docker creates only a minimal `/dev` inside a container, so the broker's and CLI's `path.exists()` check
saw none of the host devices and refused valid bindings as `device_absent`. This record makes the containerized view
match the host daemon's device tree.

## D1 — One read-only `/dev` bind on broker and cli

`compose.yaml` mounts host `/dev` at `/dev` on `broker` and `cli` using the long strict-bind syntax (`read_only:
true`, `bind.create_host_path: false`). No other service mounts `/dev`. The mount grants no `--device` attachment, no
device-cgroup allowlist entry, no added capability and no writable filesystem bind. The bind is read-only; device
access remains governed by the device cgroup and node permissions, and the broker already holds the Docker socket.
Docker bind mounts are recursive, so the host `/dev` bind also exposes host `/dev/pts`, `/dev/shm`, `/dev/mqueue`
and any nested host `/dev` mounts read-only in `broker` and `cli`; Compose offers no non-recursive narrowing, the bind
remains read-only, and device cgroup and node permissions still govern access.

## D2 — Projects still declare devices dynamically

Project-declared paths stay in `[devices]`; no per-device Compose entry is added. Rust device resolution and
`path.exists()` are unchanged. The visibility fix is the mount seam, not a policy change, and no static host device
list is maintained in Compose.

## D3 — Host paths outside `/dev` stay unseen

The bind adds only the host `/dev` tree to the containers' view. A *host* device path outside `/dev` and outside
Compose's existing mounts (such as `/var/lib/holosmith/...`) remains invisible to both containerized checks.
**Amended by ADR-0225:** an absent host path now triggers device fallback for sessions rather than refusing them;
companion devices still refuse. Paths inside the broker or CLI container — under a mounted path or in the image — can
still exist; this decision is about host paths, not container paths. Operators keep host device paths under `/dev`;
widening the mount to more of the host filesystem is a separate decision.

## D4 — Proof

`compose_contract.rs` asserts both `broker` and `cli` carry the strict `/dev` bind, no other base service mounts `/dev`,
and base `compose.yaml` declares no `devices:` entries; `scripts/verify.sh`'s `case_compose_stack` override preserves
the broker bind and asserts its read-only mount in the started stack. An existing deployment must recreate `broker` to
pick up the mount (`docker compose up -d --force-recreate broker` or `docker compose up -d --build`); the
profile-gated `cli` service gets the mount on its next `docker compose --profile cli run --rm cli ...` invocation.
