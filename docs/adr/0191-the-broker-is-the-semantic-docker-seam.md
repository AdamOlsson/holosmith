# The broker is the semantic Docker seam

The controller's temporary Docker backend still reaches the daemon through the host CLI while the role split lands.
The containerized deployment gives only the broker the Docker socket, so the boundary between the controller and the
daemon has to become a small semantic interface rather than an argument vector.

This record decides that `holosmith-broker` is the only role meant to hold the Docker socket and that callers cross one
semantic interface: `Broker::handle(Request) -> Reply` over the core `broker_protocol` types and its Unix-socket
framing. A request names a Holosmith operation (`create/start/stop/remove session`, network and proxy operations,
project/companion/product image builds, companion creation, updater launch, inspect/exists, list/sweep). No Docker argv,
capability or privileged flag crosses the interface.

## D1 — Policy is pure and deep, the adapter is thin

`policy` validates every request before any daemon call: session/companion shapes, identifiers and prefixes, the mount
whitelist (data root, projects root, the session helper and explicit session mounts; secrets only for the key-swapping
proxies; the Docker socket only for the updater), networks, logical runtime and device names against the machine's core
catalog types, and image names against product recipes or a project's content-addressed recipe image. Refusals are a
stable code and a sentence for an operator; Docker's stderr and build output stay in the adapter and build log and never
become a reply.

## D2 — One Docker port, two adapters

`docker::Docker` is the port. `HostDocker` translates accepted operations to the host `docker` CLI against the
configured daemon; `FakeDocker` is an in-memory adapter that records every operation and simulates containers, networks,
images, attachments and failures so policy and run-argument tests cover every request and refusal without a daemon.
`containers` composes every run argument vector from the shared `holosmith_core::container` shape and mount contract.
`images` owns the project, companion and product recipes, `hs-<project>:<digest>` resolution and the `<data>/images`
lock/log discipline, with one lock and one log per repository.

## D3 — The controller delegates the shared host logic and keeps its temporary backend

The controller keeps its existing `SessionBackend` and temporary Docker backend in this step, because replacing it with
a broker client is its own change. The host Docker CLI, product/project image definitions and build engine, project
resolution and container/proxy run-argument builders now live once in `holosmith-broker`; the controller modules
re-export them or hold only a thin session-row adapter that supplies its own artifact path. The two product Dockerfiles
live only in the broker crate. The controller's removal of direct Docker CLI calls remains the adapter issue.

The broker resolves its session helper and product-image binary explicitly — `--helper`/`--product-binary` or the
release tree's sibling `holosmith`, never the broker binary itself. The updater request's root, config, report and log
are constrained to the machine's install/data roots (and its own config file); the broker socket uses the controller
admin socket's discipline (0700 directory, refuse non-socket/live socket, 0600 socket); and image builds keep the
compiled-target architecture guard.
