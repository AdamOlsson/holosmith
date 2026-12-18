# A session with a working daemon runs the full gate

> **Amended by ADR-0206.** The BuildKit Sysbox full-gate run of 2026-12-18 supersedes the classic-builder
> acceptance figures below: `verify: 1940 assertions, ok`, 2658.362435 s wall, worktree 9.39 GiB plus inner Docker
> storage 15.90 GiB (25.29 GiB together), with the `web` phase and `case_sysbox_session` `SKIP` lines and an
> unlabeled stand-in image seeded into the fresh inner daemon. The default `session_disk_soft_gb` is now 40 and
> built inner Docker storage is kept until session deletion; the classic-builder 35 GiB / 1975 s run is history.

A Sysbox session's `session-init` starts an inner Docker daemon local to the container (ADR-0195), and this
repository's project recipe installs Docker Engine, CLI, containerd, buildx and compose so that daemon can run nested
containers and image builds. The gate and the text an agent reads still described every session as a container with no
Docker daemon: `scripts/verify.sh` chose its daemon-free last line from `HS_SESSION_ID` alone (ADR-0171), and
`prompts/session.md` and the operator docs said there was no daemon. That is false for a Sysbox session and hides the
full gate it can run.

## D1 — The mode is the session signal plus a working daemon

`scripts/gates.sh` holds the two predicates the gate and its checks read:

- `gate_daemon_answers` is `command -v docker` and `docker info` answering on this machine's Docker CLI endpoint.
- `gate_daemon_free_session` is `HS_SESSION_ID` set **and** `gate_daemon_answers` false.

`scripts/verify.sh` reads the mode once at its tail from `gate_daemon_free_session`; `case_gate_selection` reads the
same predicate for its nested run's expected last line. A host keeps the full-gate line whether or not its daemon
answers (ADR-0171 D1). A **Sysbox session** whose inner daemon answers is not daemon-free: it is a full run, runs the
daemon, network and image cases, and ends `verify: <n> assertions, ok`. Only a session with no answering daemon gets
the daemon-free sentence and withholds `ok`. The exit status stays **0** in every shape, and the selected-run shapes add
the same `over <k> of <m> cases` clause to whichever base shape applies (ADR-0173).

`scripts/verify-in-container.sh` remains the **host/CI wrapper**: it runs the gate in this repository's project image
on the host's Docker socket for a promotion, and a Sysbox session runs `scripts/verify.sh` directly against its inner
daemon. The tier column stays useful for what a case needs: `sandbox` needs no daemon, `daemon` needs a reachable
daemon (a host's or a Sysbox session's inner one), and `network` additionally needs a built image's pinned source.

## D2 — A Sysbox session still has no host socket and no `ssh`

The inner daemon's socket is `/var/run/docker.sock` inside the session, its data is `<data>/sessions/<id>/docker`, and
the session still carries `--cap-drop ALL`, `no-new-privileges`, the three limits and no host Docker socket, SSH keys,
home directory or `--privileged`. Its only package/toolchain route is the fixed pinned-source proxy `hs_pinned`
(ADR-0199); it has no general Internet access. The recipe guidance is part of the same boundary: a Sysbox project's
recipe installs Docker Engine (this project's `docker/Dockerfile` does), keeps `pi` at its pin, sets no `ENTRYPOINT`,
and keeps the base's final `USER node`.

## D3 — The prompts, docs and boundary tests carry the same facts

`prompts/session.md` tells an agent that `docker info` is the check, that an answering inner daemon lets it run the
project's full `scripts/verify.sh`, that `scripts/verify-in-container.sh` is the host/CI wrapper, that the image build
has Internet while the produced session has no general Internet access (a Sysbox session's inner daemon and nested
builds reach only the fixed pinned sources through `hs_pinned`), and the recipe's Docker Engine and
no-`USER`/no-`ENTRYPOINT` rules. `prompts/orchestrate.md`'s step 0 and gate step say a Sysbox session
with an answering daemon runs the full gate, while a daemon-free session still runs only `scripts/gate-quick.sh` and
leaves the full gate to the host; the merge still stops at a Linear comment because the host checkout owns the refs.
The operator docs and `AGENTS.md` state the same. `case_gate_summary` measures the predicate over stand-in `docker`
CLIs and asserts the gate's tail reads it; the session-instructions check in `case_agent_launch` and the controller
agent test hold the prompt to those facts.

## Acceptance evidence and limitations

Sysbox CE was installed and active on the development host (`sysbox-runc`, `sysbox-mgr` and `sysbox-fs`), and a
project-image container run with `--runtime=sysbox-runc`, `--cpus 2`, `--memory 4096m`,
`--cap-drop ALL`, `--security-opt no-new-privileges`, a short-path clone at `/work` and inner Docker storage at
`/var/lib/docker` ran the full `scripts/verify.sh` inside the session. The current BuildKit run of 2026-12-18 on the
integrated tree ended `verify: 1940 assertions, ok`, exit 0, in 2658.362435 s (about 44m18s). Two `SKIP` lines: the
`web` phase because the fresh worktree had no `web/dist/index.html` (a tree without one serves a placeholder on
purpose), and `case_sysbox_session: this Docker daemon does not offer sysbox-runc`, because a session's inner daemon
is not itself configured with a nested Sysbox runtime; the summary counted 1 of 88 cases measuring nothing (the `web`
phase is not a case). The run seeded an **unlabeled stand-in image** into the fresh inner daemon — `sh`, `git`,
`node`, a non-root default user and a stub `pi` answering the pinned version — because the host's `pi-agent:local`
carried an older `pi` release. That unlabeled stand-in, and the fact that a real Sysbox session with no stand-in image
seeded into its inner daemon `SKIP`s the cases that need `$HOLOSMITH_TEST_IMAGE`, are validation limitations of this
evidence. The pinned proxy allowed its policy hosts through the fixed service.

After the run the worktree measured 9,843,156 KiB (9.39 GiB) and the inner Docker storage 16,674,260 KiB (15.90 GiB),
26,517,416 KiB (25.29 GiB) together, by the controller's `du -sk` and the broker's trusted read-only helper argv
(ADR-0205). The monitor's high-water minimum available on the data-root filesystem was 18,104,360,960 bytes. The
measurement container was not server-managed, so the quota watchdog was not enforcing the key; `case_disk_quota`
tests it over fixtures. **Amended by ADR-0206:** the default `session_disk_soft_gb` is 40, which covers the measured
total with 14.71 GiB of headroom, and the built inner Docker storage is kept until the session is deleted through the
broker helper (ADR-0195, ADR-0197, ADR-0205) rather than cleaned by the gate.

The earlier classic-builder run is kept as superseded history: `verify: 3338 assertions, ok`, every phase including
all 106 serve cases ran, and the one serve `SKIP` was `case_sysbox_session: this Docker daemon does not offer
sysbox-runc`. `deb.debian.org` returned 502 in that run, so that one host's policy allowance was observed without an
allowed fetch (`case_server_images/pinned/listed` printed its note). Sampling `docker stats` over its 1975 s run
measured a 213.87% CPU peak (average 79.3%; a sampling overshoot over the 2 CPU bound) against 2 CPUs, 3.899 GiB
memory against 4 GiB, and 177 pids against 512. After that run the worktree was 13 GiB and the inner Docker storage
22 GiB (layer cache and tags accumulated by the acceptance builds), 35 GiB together against the 20 GiB default of the
time; ADR-0206 supersedes these figures.

An earlier short-path host run (`/tmp/hs`) also passed `scripts/verify.sh` with `verify: 3346 assertions, ok`, with
two `SKIP`s: `case_server_images/absent` because a host proxy container (`hs_pinned`) held `holosmith-proxy:0.1.2`,
and `case_uninstall/forced` because the host's proxies held the `egress` network; `case_sysbox_session` ran on the
host daemon there. Physical ESP32 passthrough/hotplug, live GitHub Actions/GHCR publishing, and a live GitHub
release applied by the updater remain unmeasured by request; the logical device catalogue/refusal case
(`case_runtime_device_catalogues`) and the updater's stand-in paths passed. Earlier host measurements of the
daemon/network/image/device/pinned/session-build selection and the summary/selection cases are recorded in
`docs/gate.md` and are superseded by these full runs, not used as substitutes.

## Consequences

- A session whose inner daemon answers no longer prints the daemon-free sentence or withholds `ok`; a daemon-free
  session's wording and count are unchanged, and a host's line is byte for byte unchanged.
- ADR-0105, ADR-0106, ADR-0109, ADR-0155, ADR-0156, ADR-0171, ADR-0173, ADR-0177, ADR-0179, ADR-0183 and ADR-0186 are
  amended where their "a session has no daemon" premise is about the old plain session.
- The 20 daemon-tier cases remain daemon-tier, not host-only: a daemon answers on a host or in a Sysbox session's inner
  daemon, and a daemon-free session still skips them and counts the skips.
