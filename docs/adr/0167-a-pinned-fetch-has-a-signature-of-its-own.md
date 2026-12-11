# A pinned fetch has a signature of its own, and a case's build that answers 4 is unreachable

A deploy press was refused on an image build that could not reach a registry:

```text
FAIL case_base_image_lazy/base/force/exit
```

Twenty-five minutes later the same commit verified, unchanged, on the same host. Nothing in the tree was wrong: the base
recipe's

```dockerfile
RUN npm install -g --omit=dev "@earendil-works/pi-coding-agent@${HOLOSMITH_PI_VERSION}" \
 && npm cache clean --force
```

could not reach `registry.npmjs.org`, and the gate recorded a registry that was away as a verdict about the candidate.

ADR-0111 built the channel and measured it against one host: `images::FETCH_UNANSWERED` is 4, a build's log is read for
a pinned download that never arrived, `scripts/deploy.sh`'s image phase forwards the code, and `scripts/verify.sh`'s
`unreachable` prints `UNREACHABLE <case>` and exits 4. Its classifier was written for curl's statuses on `musl.cc`, on
purpose — "an image whose own `curl` could not reach its own host is that image's failure, and reading it as this one's
would excuse a broken recipe as an outage" — so the base recipe's npm install was a second pinned fetch with a second
host and no signature, and its failure arrived as an ordinary exit 1.

There is a second half. Even where the classifier *was* right, the defect only reached a case that had an arm for it:
`case_server_images` had one, `case_base_image_lazy` did not, so a base build that answered 4 was still
`expected '0', got '1'` — a `FAIL` about the tree. The gate had no rule, only one case's copy of one.

## D1 — One signature per pinned download: the host, the instruction, and that fetch's ending

`images::unanswered_fetch(text) -> Option<Fetch>` replaces `fetch_did_not_answer(text) -> bool`, and `Fetch` is one value
per download: `CrossToolchain` (`musl.cc`, the pinned musl cross toolchain `docker/Dockerfile` fetches, instruction
`curl`) and `Pi` (`registry.npmjs.org`, the pinned pi package the base recipe installs, instruction
`@earendil-works/pi-coding-agent@`).

`Fetch::host` and `Fetch::serves` are what a failure's sentence names, so `images::failure` says *which* host and *what
it serves*: a musl failure names the toolchain host and a toolchain, an npm failure names the registry and the pinned pi
package. One signature for every fetch could only name one of them — and an operator reading a failed base build would be
pointed at a host that recipe never reaches.

The instruction is the half that keeps a log tied to *this* download. A host's name alone is a false positive: a compile
error can quote a URL, and a project's own `npm ci` reaches the same registry. A signature therefore needs the host, the
instruction the build stopped at (`>>>` line, else the layer header, else the `process "/bin/sh -c …"` line) carrying its
instruction marker, and an ending of that fetch's own kind.

**The marker is the package's name and not the version.** A build prints the install two ways — the echoed source line
keeps the recipe's `${HOLOSMITH_PI_VERSION}`, the process line carries the version the daemon resolved — and both keep the
package's name. The version itself stays `pins/pi.txt`'s, which is why `images::PI_ARG` exists: the recipe's `ARG` line
and the `--build-arg` pair are one spelling, and `tests/images.rs` holds `PI_ARG` and the package marker to the recipe
that spends them. `tests/pin_single_source.rs` keeps the version itself in one file.

## D2 — npm's ending is text, and the status only says "npm failed"

npm answers **1** for every failure it reports: a broken recipe, a pinned version the registry does not have, and a
registry that did not answer alike. So the ending cannot be the status. The signature reads npm's own classification —
the `<CODE>` of the last `npm error code <CODE>` line (`npm ERR! code <CODE>` before npm 9), with BuildKit's `#8 0.512 `
prefix read off first — and takes only the codes that mean a request never got an answer:

| code | what npm means by it |
| --- | --- |
| `EAI_AGAIN`, `ENOTFOUND` | the name did not resolve |
| `ETIMEDOUT`, `ECONNRESET`, `ECONNREFUSED` | the wait ran out, the connection broke or was refused |
| `E503` | the registry answered an HTTP 5xx |

**The allowlist is the exclusion list, and that is the point.** `E404`, `ETARGET` (a package or version the registry does
not have), `EUNSUPPORTEDPROTOCOL` and `EINTEGRITY` (a tarball that did not match its digest) are this tree's defects;
each is a broken recipe or a broken pin, and reading one as an outage is the one outcome worse than the failure this
classification exists for. That is curl's 404 exclusion (ADR-0111) restated in npm's vocabulary, and a digest that did
not match still wins over everything.

**No diagnostic anywhere in the log is read**, for ADR-0111's reason, and npm makes it sharper: npm retries a request it
could not complete, and its retries print `npm warn`. A pinned install that retried, could not complete an attempt, and
then **got its package** leaves `ECONNRESET` in the log in front of a later layer whose failure is the tree's — and the
last `npm error code` line, like the last `did not complete successfully` status, is the build's own ending rather than
an attempt's. `Fetch::Pi`'s signature also requires the final status to be 1, because the ADR-0111 rule is anchored on the
build's ending.

## D3 — The gate's rule, not each case's copy

`scripts/verify.sh` gains `run_build <case> <log> <command …>`: it runs the command, and a status of `4`
(`fetch_unanswered`, `images::FETCH_UNANSWERED`) is `unreachable <case>` with the log's last two lines as the detail,
while every other status is the command's own and the case still fails on it. `case_server_images`' hand-written arm is
that helper now, and the arms that had none use it: `case_base_image_lazy`'s `--base` and `--base --force` verbs (the
`--force` one is the reported line) and `case_project_image`'s two verbs.

The rule lives there rather than in each case because every case that builds an image meets the same fact, and a case that
forgot the arm is precisely the defect above: an outage recorded as a verdict. `unreachable` keeps its own meaning — one
marker token at column 0, exit 4 — and the deploy's image phase and `scripts/verify-in-container.sh` forward the code
without knowing about it (ADR-0111 D4).

**`case_base_image_lazy`'s lazy arm — the session create — was not converted here.** Its build fails inside a session's
start, which the API has already answered `202` for: the fact landed in the row's `status_reason` as a sentence and
nowhere as a status, so the gate could not read 4 there without either matching English or a structured field on the
row. That was a product decision this change did not make; the arm failed the case, and `case_base_image_fetch`
measured the classification the arm would need.

**Converted by ADR-0176:** the row carries the class (`sessions.status_fetch`), the app draws it, and the arm ends
`UNREACHABLE` for a host that did not answer while a broken recipe still fails the case.

**`run_build` is a helper a case opts into, and a marker is how a case that reads the status itself says why.** Six
statements in `scripts/verify.sh` invoke an image verb outside the helper, and each is safe only for its own reason, in
two groups. `case_base_image_fetch`'s `registry` and `version` arms *are* the classification: the code — `4` and then
`1` — is what they assert, so `run_build` there would end the run instead of measuring it. `case_server_images`' second
`image build --product` builds nothing, because `outstanding` reads both tags as current, so no fetch can answer 4; and
`case_image_run`'s three `image run` calls sit on an implicit build that is a `FROM` line with no fetch in it, while the
status each of them reads is the command's own.

Each of those statements carries a `# build-status:` comment line directly above it, with its own reason in that line:
the exemption lives at the site, so there is no second list of names to keep in step with the script. Directly above and
not "somewhere in the paragraph", because an exemption is a decision about one invocation and a marker free to drift is
one that ends up above a different statement.

`scripts/verify.sh`'s `unchecked_build_sites` is the needle that reads them. It drops what a shell would not run —
comments, the inside of quoted spans (a `$( … )` inside one is code again), heredoc bodies — joins a statement's
continuations, and answers one line per statement that carries the verb without the helper or the marker: the file, the
line, the function it sits in, and the statement. `case_gate_summary` runs it over this script, over five fixtures of
its own, and over a copy of this script with one unmarked build appended after its last line — the fixtures are five to
eight lines, so that copy is what measures the pass reaching the end of the real file — and holds a **floor** of five on
the sites that do go through `run_build`: a floor rather than a count, so a new case's build through the helper costs
nothing there while a wholesale move of the sites into a spelling the needle cannot see is red in the run that carries
it. **A new case that builds an image therefore reaches for `run_build`**, and one that does not is red in the run that
carries it, under a line naming what to change. A sentence is not a site: the verb appears in prose throughout that
script, which is why the needle reads statements and the fixtures include one whose only mentions of it are a comment, a
`fail` message and a row of a data table.

What it cannot see is a verb spelled by a variable, a build another helper runs, and a second verb sharing a statement
with a `run_build` call, because the exemption is a statement's first word; none of the three is a spelling that script
has, and a site that arrived that way would answer neither this needle nor the floor. `case_project_image_failure` is no
longer one of these sites at all: it creates a session whose build fails and reads the class off the row (ADR-0176), so
it holds no marker and reads no status.

## D4 — The measurement: a sibling case, with no daemon and no network

`case_base_image_fetch` puts a `docker` stand-in on `PATH` whose `build` prints the shape BuildKit prints for the base
recipe's pi install, and it has two arms:

- **`registry`** — `npm error code EAI_AGAIN`. `holosmith image build --base --force` answers **4**, its sentence names
  `registry.npmjs.org` and the pinned pi package, says this is not a recipe or a tree that is wrong, says no image was
  tagged, and does **not** name `musl.cc`. The build's kept log carries npm's code, which the sentence's tail has no room
  for.
- **`version`** — `npm error code ETARGET` for the pinned version. The same command answers **1**, and its sentence is an
  ordinary failed build: this is the arm that keeps the first from excusing a broken recipe.

The version the stand-in's log names is read from `pins/pi.txt` at case time, so the fixture prints what the build was
handed. Both arms are facts about the shipped artifact, and neither needs python3 or a daemon, so nothing can skip the
case but a missing artifact.

Below the gate, `tests/images.rs` feeds the classifier npm's six away-codes and the four it must refuse, the recorded
`EAI_AGAIN` log, the pinned version the registry does not have, npm failing in another `RUN`, and — the shape the rule is
anchored for — an npm install that retried and got its package in front of a compile error; it asserts which `Fetch` each
log answers, the sentence each one produces, and that the base recipe carries the instruction and the argument the
signature names.

## What is not measured

- **A real outage during a real gate run.** `case_base_image_fetch`'s log is the shape a real BuildKit prints, printed by
  a stand-in. What a real registry being away does is the parent's gate run, and `case_server_images` and
  `case_base_image_lazy` are where it would now say `UNREACHABLE` instead of `FAIL`.
- **The delegation extension's own install.** The base recipe installs `pi-subagents` from the same registry in a second
  `RUN`, and its failure has no signature. On a cold cache pi's install runs first, so a registry that is away fails
  there; but the extension's argument is declared *between* the two installs (ADR-0115,
  `crates/holosmith/images/base.Dockerfile`), so a release that bumps `pins/subagents.txt` invalidates the extension's
  `RUN` and everything below it while pi's install above stays cached — and a registry that is away then fails the
  unsigned extension install as exit 1, the very `FAIL` this decision exists to prevent, one `RUN` further in. Closing
  that is out of this decision's scope: it is a second host-and-instruction pair of the same rule and nothing about the
  rule would change. `ETARGET` for the extension's pin is unaffected and already stays the tree's, because no signature
  names that instruction.
- **`case_base_image_lazy`'s lazy arm**, for D3's reason.
- **npm versions before 9.** `npm ERR! code <CODE>` is accepted, and no log from that line was recorded here; the
  substring is npm's own and was read from its documentation rather than from a build.
- **A real BuildKit log for the base recipe.** The recorded shape is a real one for the lines the signature reads (the
  echoed instruction, npm's error lines, the `did not complete successfully` status), but the split between the two
  spellings of the instruction was measured with the stand-in, not with the daemon: real output may print the argument's
  name in the layer header and the resolved value in the source echo, or the other way round. Both carry the package's
  name, which is what the signature matches on, so the classification does not rest on the split.

## Consequences

- An image build whose pinned npm install did not answer answers 4 through `holosmith image build`, and a gate case that
  meets one prints `UNREACHABLE <case>` and exits 4 instead of `FAIL`.
- The sentence names the host the failing download reaches, so a base build that could not reach npm reads as a registry
  and not as a musl outage.
- A recipe that pins a version the registry does not have, an npm failure in any other `RUN`, and a tarball that failed
  its digest all stay exit 1, which is what the narrowness above is for.
- `images::BuildError` carries `fetch: Option<Fetch>` instead of a `bool`, so a caller that wants to say *which* fetch can,
  and the three callers that only need "was it one" ask `.is_some()`.
- `docs/gate.md`'s serve-phase count moves by one case, and the images group names both pinned fetches.
- A gate case that reads a build's status without `run_build` is red in `scripts/verify.sh`'s `summary` phase — naming the
  file, the line, the function and the statement — unless it carries a `# build-status:` line saying why, and the run
  that says so costs milliseconds and needs no daemon, no cargo and no artifact.
