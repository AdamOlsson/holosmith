# The wrapper a promotion runs is measured by its argument list, not by being run

`scripts/verify-in-container.sh` is the outermost layer of the proof and the only script on the promotion path that
nothing else executes. `scripts/deploy.sh`'s `gate` phase is one invocation of it, `--with-gate` is the flag the app
builds into a press, and every press of that button in the browser runs it — so the wrapper is the one file whose
breakage a promotion is the first to discover.

And a breakage was silent by construction. Its own failures end as **2**, which `gate_verdict` translates as *could not
verify* — by definition not a verdict about the tree — so nothing it does to itself reddens anything. What the gate
asserted about it was its **name**: `case_deploy_with_gate` reads the report's `gate.command` and its `image` sentence
back, which measures that `scripts/deploy.sh` calls the wrapper and never that the wrapper does the right thing. Its
specification was prose: the numbered paragraphs of its header were hand measurements, so editing one turned the next
promotion into the experiment.

## D1 — A `wrapper` phase, and the surface stood in for

`scripts/verify.sh` gains a phase that is one case, `wrapper` / `case_gate_wrapper`, beside `quick`, `summary`,
`cleanup` and `selection`, and for their reason: it needs no cargo, no daemon and no artifact, so a broken wrapper fails
a run in under a second instead of nineteen minutes into the next promotion. The phases are cheapest first, so it sits
with the two cases that cost what it costs — after `summary` and ahead of `cleanup` and `selection`, both of which spend
seconds — and in front of the two artifact phases.

The case stands in for the wrapper's surface the way the gate already stands in for a daemon in `fake_docker_ping`:

| The wrapper asks | The stand-in |
| --- | --- |
| `command -v docker` | a `docker` on `PATH` in a directory this case makes |
| `docker info` | that stand-in, answering 0 or 1 as the arm chooses |
| `docker image inspect $image` | the same, answering 0 or 1 as the arm chooses: a named `HOLOSMITH_VERIFY_IMAGE` the daemon does not have is one refusal, and an absent `hs-holosmith:<digest>` is the default path that builds it |
| `docker build …` | the same, answering 0 or 1, with `scripts/project-image.sh`, the project recipe, `VERSION` and `pins/rust.txt` copied into the scratch tree so the tag is the one this tree composes |
| `docker run … --entrypoint /bin/sh` (the tree probe) | the same, answering 0 or 1 as the arm chooses |
| `stat -c %g $socket` | a real unix socket the case binds |
| `exec docker run … "$repo_root/scripts/verify.sh" "$@"` | the stand-in records the argv and then `exec`s the command after the image, so the wrapper's forwarding reaches this case's own inner gate and its status comes back out of the wrapper unchanged |

The wrapper itself is **copied**, not shimmed: the copy is the bytes this tree ships, and it derives its own root from
`${BASH_SOURCE[0]}`, so it runs against the scratch tree it was copied into. That tree is a **linked worktree** of a
repository made in the case, which is the one shape that mounts all three of git's paths outside the tree — `.git` is a
pointer file to a git dir and a common dir elsewhere, and `git worktree list` names a cleanup root elsewhere as well,
where a normal checkout mounts none of the three.

## D2 — What the case asserts

**Forwarding.** The inner gate's stdout is its own argv, one line each, and its status is the arm's
`STANDIN_VERIFY_RC`. Three arms — 0, 1 and 4 — assert that the wrapper's status is the inner one's unchanged, which is
the whole translation a promotion depends on (0 verified, 1 the tree failed, 4 a build that could not fetch a source it
pins, ADR-0111). One argument is empty and one carries a space, because `argv []` is what a quoted `"$@"` keeps and a
`$*` would lose.

**The argv of the `docker run`**, which is the part of the header that was prose. The socket and the tcp endpoint each get
an arm, because they are each other's negative: a unix endpoint is `--group-add <the socket's own gid>` plus the socket
mounted at the conventional path, where a tcp endpoint is `--env DOCKER_HOST=…` and no socket at all. The assertions are
`--network host`, `--init`, `--user <uid>:<gid>`, the CLI and its plugin directory at their own paths, the git dir, the
git common dir and every cleanup root at theirs, the tree at its own absolute path, the work root under
`/var/tmp/holosmith-verify-<six hex>` mounted at that same path on both sides and named as `TMPDIR` (ADR-0169), the
machine's `/etc/group`, and `HOLOSMITH_TEST_IMAGE` forwarded — each against a value derived here (`stat` of the socket,
the layout of the repository this case made, the ids of the account running it) and not against a literal.

The last assertion in that arm is the **whole** argv, compared byte for byte, and it is last on purpose: the named
assertions are the facts a reader looks for, and the whole line is what makes a flag *added* to the wrapper a red line
rather than a flag no assertion noticed. The stand-in is strict in the same spirit — an argv outside `info`, `image`,
`build` and `run` is recorded and answered 1.

**The work root**, which is the one path a failed run's evidence is under on both sides of the container: named by the
digest the wrapper derives from the tree, created `0700`, and owned by the account running the gate. The case removes
the directory its own runs made, because the wrapper creates it and never removes it (ADR-0169).

**Both branches the image is decided by**, because they are two files with two endings and only one of them is a
promotion's. A caller that names `HOLOSMITH_VERIFY_IMAGE` gets that image as it is; a promotion's gate names none —
`scripts/deploy.sh --with-gate` removes both image variables — so the wrapper composes this tree's tag through
`scripts/project-image.sh tag` and builds it when the daemon has no such image. Three arms cover the second branch with
no daemon: the build answers 0 and the run reaches the inner gate with the composed tag on its argv, the build answers 1
and the wrapper refuses, and `VERSION` names no version so the tag cannot be composed at all. The tag every assertion is
against is `scripts/project-image.sh tag`'s answer **in that scratch tree**, and the tree carries the four tracked files
those two scripts read, so a literal or a fixture would be the second spelling of a digest this repository already
computes twice.

**The eight refusals an arm can reach**, each exit 2 with nothing on stdout: no `docker` CLI on `PATH`, a
`DOCKER_CONTEXT` with no `DOCKER_HOST`, no daemon answering at the endpoint the CLI was asked about, a tree the probe
cannot see (which is a bind source resolved to nothing rather than an error, ADR-0035), a named image the daemon does not
have, a tag that cannot be composed, a project image that could not be built, and a root invocation, which a case can
reach only through a shimmed `id`. Five of them are one sentence on stderr and use the one-line shape; the three about
the image cannot, and that is the wrapper's own design rather than an arm's leniency — `verify-in-container: building
<tag> …` is printed before the build, and `scripts/project-image.sh` prints a cause of its own — so those arms assert
exit 2, nothing on stdout, that cause above, the wrapper's sentence as the **last** line, and the daemon's recorded
argv, which is what proves the branch was taken at all. **A run of this case by uid 0 withholds the CLI arm** and counts
its four assertions: the wrapper asks `id` before it asks for the CLI, so a root account cannot reach that refusal at
all, and `case_gate_cleanup`'s as-root arm is the shape the gate already gives a fact it cannot measure there.

## D3 — What was refused

- **Running the real wrapper in a case.** It is `scripts/verify.sh` in a container, so a case that ran it would be this
  gate running itself: recursively, for nineteen minutes, and inside a session it would want the daemon socket the
  wrapper exists to hand over. A measurement that costs the proof it measures is not a gate case.
- **A stand-in `scripts/verify.sh` alone.** With no daemon stood in for, the wrapper's own refusals and its `docker run`
  would be reached by every arm as a refusal, so the case would measure argument parsing and nothing else — and the
  refusals *are* the difference between a red tree and a host that could not verify one.
- **Asserting the header's paragraphs by `grep`.** The gate already does that much, and a sentence being in the file is
  what a comment is for; the point is the argv the sentence describes.
- **A flag on the wrapper that skips a step for the gate's sake.** The wrapper parses nothing (its header says so, and
  `scripts/deploy.sh`'s replay clause depends on it), and a switch added to make it testable would change the thing under
  test.

## D4 — What stays a promotion's measurement

Every fact the flags **produce**: that the mounted CLI really reaches a daemon, that the socket's group really lets it
connect, that the tree really is a path the daemon resolves, that `--network host` really is what reaches a container's
own address, and that `--init` really is what forwards a `TERM`. A stand-in `docker` proves the argument list and not the
namespace, and the namespace is what a promotion on the machine that owns the daemon measures.

Two of the wrapper's ten refusals stay unmeasured too, and the case says so rather than pretending: the two about the
work root (one that cannot be created, and one owned by another account). Those need a directory this account does not
own, which no arm inside a case's own scratch tree can be. What the case does measure about that pair is the shape of the
work root it created — mode, owner, name — which is the half a case can hold.
