> Amended by ADR-0199: a boot now also starts and prefixes `hs_pinned`, so the gate's proxy set is four.

# A gate boot is another machine, and its names carry the gate's prefix

> **Amended by ADR-0200.** A Sysbox session whose inner daemon answers runs the full gate rather than the daemon-free
> half; the daemon-free wording remains only for a session with no answering daemon.

Measured on a machine that was serving: after a green `scripts/verify.sh`, `docker ps -a` showed nothing of the run and
the machine's `serve` was still up and healthy — and its `hs_egress`, `hs_key` and `hs_mcp` were **gone**. `doctor
--full` then reported `proxy: fail` three times, a session created in that window had no key proxy, and the recovery was
`systemctl --user restart holosmith`. The gate had taken the machine's three proxies and never put them back.

Two cases did it, and both were green for it. `case_server_images` "owns the absent state" of the three product image
tags, so it began by `docker rm -f` of `hs_egress`, `hs_key` and `hs_mcp` — a running container pins the tag it was
started from, and an untag over one refuses. `case_uninstall` drives a teardown, whose second step is those same three
names: the config it was handed named no prefix, so the names were the machine's.

**The third path is the worse one, because it left the machine serving rather than not serving.** Every `serve` boot that
runs a container backend — `docker` and the `server` role, which is the shared boot and every case that measures a
session, not the `stub`-backed ones, a hub, or the pre-flight refusal — `rm -f`s its three proxies and starts them again
from **its own** config, and nothing stops them when the boot does (`container.rs`'s `proxy_name` says exactly this,
because it is what `smoke_` exists for). The gate's boot was handed a config naming no prefix, so it destroyed the
machine's proxies and re-created them under the machine's names from the **gate's** data root: the key proxy came up
mounting the run's key store instead of the machine's, the egress proxy came up with none of the per-session network
joins, and the machine went on serving sessions with them. A `doctor --full` on that machine reads `proxy: pass` three
times — the containers are running — and the sessions they serve are the broken part. **All of it is exactly what
ADR-0089's header says a sweep must not do**: that sweep kills only processes carrying a dead run's marker and "never
touches a container", because it cannot tell whose a container is. (The one exception that sweep now points here for is
`gate_sweep`, whose namespace no boot outside this script can compose.)

## D1 — A gate boot is booted with `container_prefix` and `network_prefix`, from one place

The product already models another machine: `Config`'s two keys, and `scripts/smoke.sh` sets both to `smoke_` so a smoke
run's session containers, session networks, three proxies and self-test target are its own. The gate takes the same
mechanism, and `scripts/verify.sh` declares one value beside its other run constants:

```
gate_prefix="gate_"
```

`ensure_gate_prefixes` writes the two keys into every config a boot is given, `start_serve`'s and `start_peer`'s — the
shape `ensure_projects_root` already had, and for its reason: a fact about the *run* is injected where every boot passes
rather than repeated in thirty fixtures. A config that already names a prefix keeps its own spelling, which is what keeps
the deploy's rendered config (`container_prefix = ""`, explicit) and any future fixture that is *about* prefixes honest.
The two boots that make their own config and read a container name through it call the same helper: `case_doctor_full`,
whose `doctor --full` reports one `proxy` line per container, and `case_status`, whose `proxy` lines are the daemon's
answer. The rest start nothing a name is read from — a hub, a `stub`-backed machine, the preflight refusal, and the deploy
cases' machines inside containers of their own.

**The names are composed in four functions and nowhere else**: `gate_session_container <id>` for `<prefix>s_<id>`,
`gate_session_network <id>` for `<prefix>agents_<id>`, `gate_proxy <egress|key|mcp>` for `<prefix>hs_<word>`, and
`gate_probe_network` for `<prefix>holosmith-selftest`. They are the shell's spellings of `container::container_name`,
`container::network_name`, `container::proxy_name`, `key::key_proxy_name`, `mcpproxy::mcp_proxy_name` and
`selftest::Names::of`, and a case that spelled one itself would read nothing a boot made.

**One product change was considered and is not made.** The prefixes are a product mechanism and the product already
composes every name from them; what was wrong was a script that booted a machine of the machine's own names. Nothing
here changes a name the product builds, and a case that cannot express its subject without the machine's names is said
below rather than given a second mechanism.

## D2 — The sweep is by prefix, at the start and at exit

`scripts/verify.sh` now removes every container and network whose name begins with `gate_prefix`, containers first, twice:
before the first phase, and from its `EXIT` trap. The start sweep exists because a **killed** run leaves containers that
`scripts/gate-cleanup.sh` never sees (that script sweeps processes and work directories), and a leftover `gate_hs_egress`
pins `holosmith-proxy:<version>` — the one tag `case_server_images` has to be able to take away, so the next run would go
red for a reason that is not the tree. The exit sweep is the other half: a boot starts the three proxies and nothing stops
them, so a run that did not sweep them left them behind — which is what the machine's `docker ps -a` was showing.

**A delete by prefix is right here and is still wrong for `s_`.** ADR-0089's rule exists because a sweep over a name a
stranger can also hold takes a container it did not make: `s_<id>` and `hs_egress` are a machine's names as much as this
run's. `${gate_prefix}` is not — no boot outside this script composes it, a serving machine's proxies cannot answer to
it, and the config that wrote it is the run's own. One run of this gate at a time is still the rule, and it is what keeps
that namespace the run's.

`hs_images_` stays in the filter, because it is the pair the image case used to run by hand: a hit costs one `docker rm`
and a miss costs nothing.

**Both filters are anchored, and that is what makes "begins with" true.** `--filter name=` is a regexp searched over
the name, so a bare `gate_` also takes a container whose name merely carries those letters somewhere in it — which is
not a namespace by construction, whatever the prefix is worth. The filters read `name=^/?${gate_prefix}` and
`name=^/?hs_images_` for containers and `name=^${gate_prefix}` for networks: the `/?` is there because a container's
`name` is its own `/name` on the daemons that answer it that way, so anchoring on `/` alone would list, and therefore
remove, nothing at all.

## D3 — The two names that are still the machine's, and what the cases do about them

Two names a run must read or take away have **no prefix in the product**, and both are the machine's by construction:

- **`holosmith-proxy:<version>`** — the tag `case_server_images` must be able to untag to prove a build. A serving
  machine's proxies are running containers of it, `docker image rm -f` refuses an image a container holds, and `docker
  inspect` keeps answering. The case's absent state is therefore **not a serving machine's to give**, and the case says
  so: it removes the gate's own proxies first (they are the only containers this run started from the tags), asks the
  daemon which containers hold each tag, and for each tag a container of the machine's holds it prints one `SKIP` line
  naming that container instead of removing it — one line per held tag, because the three tags are three separate
  measurements and one slot over three would drop two of them without a line saying so.

  **A held tag is not a current tag, and that is the mistake a sentence arm can make.** `images::outstanding` decides a
  build from the four `org.holosmith.*` labels, not from the tag's existence, so a held tag may be either — and during a
  promotion the machine serves one release while the gate builds another, whose `git-tag` and `binary-sha256` labels
  differ, so the verb legitimately rebuilds both tags over live containers (a `docker build -t` retags; only `image rm`
  refuses) and answers `built 2 images: …`. What presence *does* decide is the direction the removal exists for: a tag
  this case removed is certainly not current, so a no-op there is the failure to catch. The arm therefore states its rule
  as one sentence: **the build's sentence must name every tag this case made absent, and `no image needed building` is
  accepted only when it made none absent** — `built 2 images: <proxy>, <base>` alone when both were removed, that or
  `built 1 image: <the one removed>` when one was (the spellings are `images::ensure`'s, proxy before base), and any of
  the four when none was, because which held tag is stale is the labels' answer and the case must not spell that read a
  second time. Every other arm (labels, base contents without a toolchain, the boot's three prefixed proxies, `doctor
  --full`, the project image, the second build's idempotence) runs unchanged. A forced build is not the answer:
  `--force` passes `no_cache`, so every gate run on a serving machine would pay a full rebuild of both product recipes
  for a fact `tests/images.rs` already covers.

  **The three sibling cases that assert the base's absence ask the same question.** `case_project_image`,
  `case_project_image_failure` and `case_base_image_lazy` all untag `holosmith-base:<version>` and assert it, and a
  session in a project **without** a recipe runs exactly that tag — so a serving machine with one such session holds it,
  and the untag refuses for all three. They call the same helper (`tag_held_by <image>`: the name of a container of the
  machine's built from it, or nothing — asked of every container state, `docker ps -a`, because a stopped container pins
  the tag as surely as a running one, and checked against the tag's own image id rather than the filter's say-so, since a
  session in this repository's project image is built *from* the base and holds nothing), and each prints one `SKIP`
  naming the holder and the arms it could not measure: the absence and the rebuild for the failure case, those plus the
  base's own log for `case_project_image`, and those plus the create's rebuild and log for `case_base_image_lazy`. Every
  other arm of those three runs.
- **`egress`** — the machine's network, created by whichever `serve` booted first and never removed by a boot. A serving
  machine's proxies are attached to it, so `uninstall`'s third step legitimately refuses: the product prints
  `uninstall: network: failed: … a container is still attached`, stops the report there and exits 1. `case_uninstall`
  measures both states rather than engineering the network away: it removes the gate's own proxies first so what is left
  attached is the machine's or nothing, and `egress_held` is the one fact that says which. When the network is held, the
  case asserts the refusal, the sentence naming an attached container, the network still there and **the same endpoint
  ids attached to it** — a set read before and after, not the three names, because only `hs_egress` and `hs_mcp` are ever
  joined to `egress` (the key proxy is a mount, not an endpoint) and a machine's key proxy may be down while it serves —
  and the second run's same `failed` line with the `resume` command a failed step prints; the `--purge --force` arm skips
  with one line, because a failed step stops the report before the data step and this case may not reorder the product's
  steps. When it is not held, every arm is the one it always was, and the case removes and re-creates the network exactly
  as it always did.

`crates/holosmith/tests/selftest.rs` was the same defect in `cargo test`: `selftest::Names::of(&Config::default())` on a
serving host creates `holosmith-selftest`, joins the **machine's** `hs_egress` and `hs_key` to it and leaves again, which
hands a running session a route it did not ask for. The test now composes `verify_` for both prefixes and asserts on that
network name. **`verify_` and not `gate_`**, and the difference is load-bearing: `scripts/verify.sh` sweeps `gate_…` at
its start and from its `EXIT` trap, so a `cargo test` sharing the value would be swept by a concurrent gate run mid-test
and would sweep that run's containers itself; nothing owns `verify_`, which is safe because no sweep can delete it and
`Runner::create_network` reuses a network already there. The pair — the probe seeing the proxy once it is joined — is then
simply not measured there, which is the arm `selftest::run` answers with a `debug` line and `Outcome::Passed`;
`case_network_selftest` is where the pair is measured, on a machine it booted itself.

## What was rejected, and why

- **Restore what was taken, by restarting the machine's `serve`.** The gate does not own the machine's service: a run in
  a session's container has no `systemctl --user` for the host, a run on a host would be restarting a server someone is
  using mid-run, and a proxy restored that way is a new container with new joins — the sessions that were live during the
  run are exactly the ones it would fail to restore. It also makes the gate's green depend on a write to the machine,
  which is the one thing a measurement must not do.
- **Document that a gate run leaves the machine without proxies.** It is a real, measured outage with a real recovery, and
  the repository already had the mechanism for another machine: `smoke_` exists for precisely this reason. A doc sentence
  would have recorded the damage rather than the fix, and the evidence above is that an operator notices the damage
  before the doc.
- **Sweep by container id.** The run records the ids of what it starts, and the sweep removes those. This loses on the
  failure it exists for: a run killed between a `docker run` and the record of its id leaves the container, and the next
  run — the only thing that will ever clean it up — does not know the id. A name the next run can *compose* is the only
  handle that survives a run's death, and that requires a prefix, which is D1.
- **Prefix the image tags and the `egress` network too.** Both are the machine's by design: the tag is what `doctor`,
  the deploy and `image build --product` all read, and the network is what every session's egress proxy attaches to. A
  prefixed tag would be a second product image per run to build and collect, and a prefixed network would be a second
  `egress` for a session to be joined to. D3's two arms are what a gate says instead of taking what it cannot own.

## What measures it

- **`scripts/verify.sh`'s own run** on a host: after it, `docker ps -a --filter name=^/?gate_` is empty and
  `docker network ls --filter name=^gate_` is empty (the two sweeps), and a run on a **serving** machine leaves
  `hs_egress`/`hs_key`/`hs_mcp` running — which is what `case_smoke` asserts by id, by `case_uninstall`'s held arm, and
  by `case_server_images`' `SKIP` lines, one per held tag, each naming the container that holds it.
- **`case_smoke`** makes the machine's three proxies only when the machine has none, and removes only what it made: a
  serving machine's ids are the sentinel and are compared before and after the run. The stand-ins it does make are
  recorded by **id** where they are created, and removed by id — by the case at its end and by `cleanup` on a failure
  path — so a create that fails after two of them, or a `fail` between the creation and the removal, cannot leave three
  containers under the machine's names for the next run to read as the machine's.
- **`case_network_selftest`** asserts the boot's own probe network is gone, by the prefixed name, so the assertion is
  about this run rather than about a network another machine left.
- **`crates/holosmith/tests/selftest.rs`** composes `verify_` and asserts on the prefixed names; on a machine with no
  daemon or none of its own containers it skips or passes, and never joins the machine's proxies.
- **A host's `scripts/verify.sh`** is still the only proof of the daemon-shaped half: this container has no daemon, so the
  worker gate measures the tree's compile and the daemon-free half only, and its last line says the tree is not proven.

## What this does not measure

- **A `SIGKILL`ed run's containers on a machine that then never runs the gate again.** The start sweep is the cleanup, and
  it runs — one run at a time, and the next run is what converges. A machine that runs the gate once and is killed is a
  machine with `gate_`-prefixed containers on it, which is the state the prefix makes *identifiable* rather than the state
  it removes.
- **Two gate runs at once on one machine.** The prefix is `gate_` for both, so the sweeps would take each other's
  containers. This was already true of `smoke_`, and of the image tags, the `egress` network and the pinned ports; the
  namespace is global in exchange for a name the next run can compose, and one run at a time stays the rule.

  **Except that the gate always runs itself nested, and that run is safe for a phase order.** `case_gate_selection`
  executes the real `scripts/verify.sh` more than a dozen times — its preamble and its `EXIT` trap, `gate_sweep`
  included — against the tree it is reading, so a gate run does contain a second gate run, whose sweep would take the
  outer run's containers. What makes it safe is where that case sits: every `case_gate_*` case is in a phase that runs
  **before** `build`, `embed` and `serve` (`quick`, `summary`, `wrapper`, `cleanup`, `selection`), so the outer run holds no
  `gate_`-named container at that moment and the inner run's sweeps find only its own. A nested-gate case placed after a
  phase that boots a machine would make the two sweeps each other's, and that is the one ordering fact those cases rest
  on.
- **The gate's `egress` network creation.** A boot ensures the machine's `egress` network and no sweep removes it: it is
  the machine's name, and removing it would be taking something of the machine's — the same rule D3 states for the tag.
  `case_uninstall` removes and re-creates it, which is that case's own act on a network nothing of the machine's was
  attached to, and not a sweep's (D3).
