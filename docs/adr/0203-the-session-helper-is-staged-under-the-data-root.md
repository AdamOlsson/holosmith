# The session helper is staged under the data root

A session's container runs `holosmith pty` mounted read-only from one host path. The Docker daemon resolves that bind
source in the host's namespace, not in the broker's container, and the controller names the same path when it asks the
broker to create a session. A path beside either role's binary is therefore wrong in the containerized stack: the
controller image does not carry the helper, the broker's `/usr/local/bin/holosmith` is not a host path, and the two
roles cannot agree on a file only the broker image holds.

## Decisions

- `holosmith_core::container::session_helper_path` owns the one path: `<data_root>/bin/holosmith`. Both the controller
  and the broker derive it from the shared data root.
- The broker's `--helper` (or sibling `holosmith`) is the source artifact inside the broker container. On startup, before
  it serves the Unix socket, the broker copies it to the canonical path under the data root. The copy is written under
  a temporary name in the same directory and renamed into place, so readers see either the previous helper or the
  complete new one.
- The broker validates session requests against that staged path, mounts it read-only into the session, and keeps
  `--product-binary` for the image builder's `COPY holosmith /usr/local/bin/holosmith` context.
- The controller resolves its default helper from the shared data root instead of its own executable path. Tests may
  still override the path through `BrokerBackend::with_helper`.

## Consequences

The helper lives at `<data_root>/bin/holosmith`, which must be on the host bind mount the daemon can see. The controller
image needs no copy of the helper binary, and the controller and broker cannot drift to different helper paths.
