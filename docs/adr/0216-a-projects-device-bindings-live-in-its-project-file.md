> **Amended by ADR-0218:** `broker` and `cli` now mount the host `/dev` tree read-only, so device-presence checks
> resolve against the container's view of that host tree rather than Docker's minimal container `/dev`.

> **Amended by ADR-0225:** D3's absent-device refusal is replaced by device fallback: an absent device (or a Docker
> create refusal of the device arguments) starts the session without any requested devices, and a new user-initiated
> session records a device notice. Unknown or restricted devices and companion devices still refuse.

# A project's device bindings live in its project file

ADR-0193 split logical capabilities into machine-owned catalogues: `[runtimes]` and `[devices]` lived in
`/var/lib/holosmith/config.toml`, while `holosmith.toml` only named logical names. This record moves the device half:
the `[devices]` binding table now lives in the project's own `holosmith.toml`, and machine config has no `[devices]`
key. Machine config keeps `[runtimes]`, because a project still requests a logical Docker runtime the machine maps.

```toml
# project holosmith.toml
[devices]
esp32 = { path = "/dev/ttyUSB0", gid = 993 }

[session]
devices = ["esp32"]
```

## D1 — The exact table moved

`[devices]` keeps the same schema it had in machine config — a logical name mapped to an absolute host `path`, an
optional `gid`, and an optional `projects` allow-list — parsed by the project file's strict parser with the same
unknown-key, type, position and value rules. The machine config's `[devices]` section is removed and is refused as an
unknown key. A project with no `[devices]` table has an empty device catalogue.

The project's `[session] devices` and each companion's `devices` still select logical names; they now resolve against
the project's own `[devices]` table. The broker reads the host project checkout when creating or validating a session or
companion, builds that project's `DeviceCatalog`, and resolves the request against the host filesystem exactly as before
(`--device <path>:<path>`, optional `--group-add <gid>`). The controller and broker protocol still carry only logical
names; no host path or group id is trusted from a request body.

## D2 — Trust boundary

A committed project file now names a host device path and group id. Only a repository the operator trusts to run on the
machine should be added; a project file is already the recipe boundary that can install arbitrary image content, and
this record extends it to the device binding. The optional `projects` allow-list is kept so the exact configuration
setup moved unchanged, though a binding in one project's file is normally unrestricted.

## D3 — Refusals, doctor and hotplug are unchanged

Unknown, absent and restricted devices keep their refusal codes and sentences, now naming the project's
`holosmith.toml` for an unmapped name. **Amended by ADR-0225:** unknown or restricted devices keep their refusals, but
an absent device (or a Docker create refusal of the device arguments) no longer refuses a session: device fallback
starts it without any requested devices, and a new user-initiated create records a device notice. Companion devices
still refuse. `doctor --quick` and `--full` read each project's bindings and requests per
project: `--quick` reports problems as `info`, `--full` as `fail`. Devices still attach at container create, so a
hotplugged device or a changed binding needs a resume or recreate. `holosmith image run` still applies neither the
session runtime nor devices.
