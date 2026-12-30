# A session starts without devices and leaves a device notice

ADR-0193 D3 and ADR-0216 D3 refused a session create, resume or recreate when a mapped device path was absent, and a
Docker create refusal of the device arguments failed provisioning the same way. One unplugged optional device therefore
blocked every session start for a project. A configuration mistake still deserves a hard refusal; an operational
absence should not.

## D1 — Device fallback at provision time

Every container provision — a new session create, a resume, startup recovery and update repair — tries once with the
project file's full `[session] devices` set. An operational attachment failure — `device_absent` or a Docker create
refusal when the device arguments are present — starts the session **without any requested devices**. The rule is
all-or-nothing: there is no partial attachment and no retry with a subset.

Configuration errors remain hard refusals: `invalid_device`, `unknown_device` and `device_not_allowed` refuse the
session as before. Companion devices are unchanged hard refusals; device fallback does not apply to them (ADR-0196).

## D2 — A device notice on a new user-initiated create

Only a new user-initiated session create that took device fallback records an unacknowledged **device notice** on the
session, naming the omitted logical devices in requested order. The session record carries `device_notice` in its
`GET` and list JSON. The acknowledgement route `POST /api/sessions/{id}/device-notice/ack` answers `204` and clears it
server-side.

The web session screen shows an unacknowledged notice once as a modal with the exact copy
`Devices could not be attached: esp32_0, esp32_1. The session started without them.` and an `Okay` button; Escape or
the backdrop dismisses it with the same acknowledgement. Any client that opens the new session screen before
acknowledgement sees it once, and a reload before acknowledgement shows it again. A transition to `error` clears the
notice. A resume, startup recovery and update repair record no notice, and the sessions screen never shows it.

## D3 — Unchanged surfaces and consequences

`doctor` is unchanged: `--quick` reports a missing device path as `info`, `--full` reports it as `fail`. Devices still
attach only at container create, so a hotplugged or restored device needs a resume or recreate, which retries the full
requested set. Runtime selection and refusal, the image run shape and companion handling are unchanged.

Trade-offs: one missing device drops every requested device, keeping the attachment shape predictable with no
partial-attach asymmetry, and resume, startup recovery and update repair start without devices with no notice — the
notice is a creation-time warning and `doctor` reports missing paths. Rejected: keeping the refusal (one unplugged
device blocks every session), partial attachment (a surprising per-device asymmetry), and fallback for companions
(their attachment failure rolls the create back and refuses, ADR-0196).

## D4 — Proof

Broker policy and attachment tests cover absent-device and Docker create-refusal fallback, the all-or-nothing omitted
set, hard refusals for `invalid_device`, `unknown_device` and `device_not_allowed`, and companion refusal. Controller
and API tests cover the notice recorded only on a new user-initiated create, the `device_notice` field on GET and list
JSON, acknowledgement clearing it, reload before acknowledgement, clearing on transition to `error`, and no notice for
resume, startup recovery or update repair. Web node tests cover the modal copy, Okay, Escape and backdrop dismissal,
and the sessions screen never showing the notice. In the gate, `case_runtime_device_catalogues` runs the broker's
filtered `logical_runtime_and_device_catalogues` test, covering `--runtime`, `--device`/`--group-add`, absent-path
device fallback, the `runtime_unavailable`/`unknown_runtime`/`device_not_allowed` refusals, present companion
arguments and remove/recreate cycles; Docker create-refusal retry, multi-device all-or-nothing,
`invalid_device`/`unknown_device` and companion device refusals are covered by the other broker tests, and the device
notice by controller API and web node tests.
