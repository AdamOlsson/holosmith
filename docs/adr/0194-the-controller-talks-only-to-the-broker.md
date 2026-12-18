# The controller talks only to the broker

ADR-0191 made `holosmith-broker` the one role meant to hold the Docker socket and defined its semantic interface.
This record removes the controller's temporary Docker backend and its direct Docker CLI calls.

## D1 — One port, two adapters

`controller::broker_client` owns the client side of the semantic interface: the framed Unix-socket transport,
request timeouts (with a longer bound for image builds), refusal mapping to a stable code and sentence, and a fresh
connection per request so a restarted broker is picked up. It exposes one port, `BrokerPort`, with two adapters:
`UnixBroker` for the real socket and `FakeBroker` (also `InProcessBroker`) for controller tests. Tests can script
responses, failures, refusals and attached-session output/exit through the fake without a daemon.

## D2 — The backend seam stays; the Docker adapter goes

`SessionBackend` remains the controller's lifecycle seam with the `StubBackend` and `BrokerBackend` implementations.
`backend/docker.rs` and the controller's host Docker CLI module are deleted. `BrokerBackend` keeps host git worktrees,
the session's pi-home files and the controller's recording, and maps network, proxy, session container, stop, resume
and delete operations to broker requests. Reconcile lists and removes stale containers and networks through the broker,
and proxy attachment/detachment is requested per session by the row's Internet flag and the machine's `[linear] mcp`
mode. The broker applies its policy and is the only process that executes `docker`.

## D3 — Attached terminal as a broker stream

A session's terminal cannot be a detached container: the controller writes pty frames to the container's stdin and
reads its stdout as the terminal's bytes. The broker protocol therefore adds `AttachSession`: the broker validates the
session, replies `Attached`, starts the prepared container with its stdio attached (`docker start -a -i`), and keeps
that same Unix connection in a framed stream of `StreamMessage` values (`Input`, `Output`, `Error`, `Exited`). The
controller's `StreamAgent` records output into `terminal_chunks`, fans it to panes and reports the exit to
`ExitWatcher`/`Exits`, preserving the existing terminal and exit semantics. The broker returns `Output`/`Error` before
`Exited`, so the controller sees the same tail a local attached process produced.

## D4 — Startup checks and policy

The controller's startup preflight asks the broker `Ping` instead of opening the Docker socket; the host CLI's
`doctor` keeps its direct daemon check because it runs on the host account that owns the socket. The controller's
startup network, proxy and isolation self-test go through broker requests (`EnsureNetwork`, `EnsureProxy`, `SelfTest`).
The broker's `SessionImage` resolves/builds a project's session image and probes its pinned pi version and delegation
extension for the controller's launch line and version assertion; image build failures keep their refusal code/sentence.
The host CLI's image build wrapper remains in the CLI crate and uses the broker crate's shared image engine directly.

## D5 — A server install carries and starts the broker

`scripts/deploy.sh` installs `holosmith-broker` beside `holosmith` in every release directory (and `--ssh` copies and
verifies both binaries). A Docker-backed `serve` starts its sibling broker when no broker answers the machine's socket,
inherits its streams, and stops it when the controller exits; a machine that already runs a broker keeps it. This is the
host lifecycle until the Compose deployment owns both roles.
