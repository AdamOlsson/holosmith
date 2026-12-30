> **Amended by ADR-0216:** the `[devices]` binding table moved from the machine config to each project's
> `holosmith.toml`. The machine config keeps only `[runtimes]`; the device half of this record's ownership split,
> including the security argument against project-named host paths, is superseded. Resolution, hotplug and doctor
> behaviour below still hold with the per-project catalogue.

> **Amended by ADR-0225:** the absent-device refusal in D2–D4 is replaced by device fallback: an absent mapped path
> (or a Docker create refusal of the device arguments) starts the session without any requested devices, and a new
> user-initiated session records a device notice. Doctor reporting and hard refusals for other device errors are
> unchanged.

# Machine config owns host runtimes and devices; projects name logical capabilities

A project's `holosmith.toml` runs in containers on a machine the project does not own. The project may need a Docker
runtime other than `runc` (sysbox, for example) or a host device such as a USB serial adapter. Letting a project file
name a host runtime or `/dev` path directly would let a repository choose arbitrary host privileges, while a machine
key naming a project's recipe would make every project's runtime a machine edit. This record splits the two: the
machine's config owns the **catalogue** mapping logical names to host objects, and a project file names only the
logical capability.

```toml
# machine ~/.config/holosmith.toml
[runtimes]
sysbox = "sysbox-runc"

[devices]
esp32 = { path = "/dev/ttyUSB0", gid = 993, projects = ["firmware"] }
```

```toml
# project holosmith.toml
[session]
runtime = "sysbox"
devices = ["esp32"]
```

## D1 — One core catalogue, shared by broker, doctor and image decisions

`RuntimeCatalog` and `DeviceCatalog` live in `holosmith-core` beside the typed `RuntimeName`, `DeviceName` and
`DeviceBinding` values. The machine config parses `[runtimes]` and `[devices]` with the same strict unknown-key,
wrong-type and duplicate rules as every other key; `runc = "runc"` is the built-in default so a project that names no
runtime keeps Docker's default. A device path must be absolute; `gid` is an optional `u32`; `projects` is an optional
allow-list whose entries are valid project names and unique. Logical names use the existing lowercase identifier
alphabet and never contain a host path.

The broker, doctor and image-run path build their catalogue from the same config and call the same resolution; there is
no second spelling of a runtime or device mapping.

## D2 — Resolution validates against the host at create time

The broker asks its Docker adapter for the daemon's runtime list and its device filesystem adapter whether the mapped
path is present. A logical runtime not in `[runtimes]`, a mapped host runtime the daemon does not offer, an unknown
logical device, a device mapped outside the requesting project, and a mapped path that is absent each produce a stable
refusal code and a sentence naming the logical name and the fix. The broker then composes `--runtime=<host-runtime>`
(omitting the flag for default `runc`), `--device <path>:<path>` and `--group-add <gid>` when configured. Companions use
the same validation and argument composition. Tests drive the pure catalogs and broker policy through a fake runtime
list and a fake device filesystem; production uses `docker info` and `stat`/path existence.

## D3 — Hotplug is a resume/recreate fact, not a live attach

A Docker device is attached when a container is created. A device that appears after a container is running is not
attached by Docker; the operator resumes or recreates the session so the create-time validation and arguments run
again. A create or resume while the mapped path is absent is refused rather than silently starting without the device.
**Amended by ADR-0225:** every provision — create, resume, startup recovery and update repair — now tries the full
requested device set once and falls back to starting without any requested devices; only a new user-initiated create
records a device notice, and companion devices still refuse.

## D4 — Doctor reports mappings without changing a plain machine's list

`doctor --quick` and `--full` add `runtime:` and `device:` findings only when the machine configured a non-default
mapping or a project requested a logical capability. **`--quick` reports catalogue problems as `info`, never as
`fail`**: it is the unit's `ExecStartPre` and the deploy preflight, an optional device or runtime may be absent while
the machine is still fit to boot, and the broker refuses the create that asks for it (D3). **`--full` reports the
same lines as `fail`**: a configured host runtime absent from the daemon's list, a configured device path absent, and
a project request with no machine mapping naming the project and the `[runtimes]`/`[devices]` key to add. A machine
with only the built-in `runc` default and no device declarations prints no extra lines, so its existing report remains
unchanged.

`holosmith image run` stays in the default `runc` shape and does not apply project `[session]` runtime or devices; it is
a CI check of the image, not a session creation with host capabilities.
