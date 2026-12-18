# The base image carries the delegation extension, and its two deadlines are config keys

> **Amended by ADR-0200.** `prompts/session.md` now tells an agent that a Sysbox session has an inner Docker daemon
> (no host socket or `ssh`), that `docker info` decides whether the full `scripts/verify.sh` can run there, and that
> the recipe installs Docker Engine with no `ENTRYPOINT` and the base's final `USER node`.

A session could not run this repository's ticket flow. The flow hands the implementation to a child agent, and a
session's pi had no delegation tool: `pi-subagents` is a package a host installs into its own agent directory
(`~/.pi/agent/extensions/subagent`), and a session's container has that directory empty. A session also has **no
network**, so an extension installed at session time is an extension that never arrives, and no config key could
change that — ADR-0105's rule is that what a session can run is exactly what its image put there.

The fix is three facts about one image, and each has one spelling:

- **the base recipe installs `pi-subagents`** at a pinned version, from npm, as a global package — so every project's
  sessions have it, and a project's own recipe inherits it by being `FROM` the base (ADR-0123);
- **a launch in an image that has it loads it**, from the image's own directory, with one constant
  (`agent::SUBAGENTS`), asked of the image once per image per process and recorded on the launch line;
- **its two deadlines are Holosmith's**, in one `[agent]` section, rendered into the session's agent directory on every
  start.

## D1 — the pin is a file and the version is a build argument that is not a label

`pins/subagents.txt` holds the version and `pins::subagents_version()` reads it, as `pins/pi.txt` does for pi.
`tests/pin_single_source.rs` walks every tracked file and fails if the version appears anywhere else, so the recipe
cannot hold a literal — which is why it takes `HOLOSMITH_SUBAGENTS_VERSION` and why `images::Expectation::build_args`
passes it.

**It is the first build argument a product image takes that no `LABEL` writes**, and that changes a sentence that was
true until now: `build_args`' doc comment said "the four are the labels' and nothing else", and
`tests/images.rs` counted four `--build-arg` pairs. The rule it was stating is ADR-0115's — a value a `RUN` spends is
declared above that `RUN`, and a value only a label writes is declared last — and this argument is the spending kind,
declared between the pi install and the extension's. What it is **not** is a label: nothing in `version --json` or
`doctor` reports a subagents version, the skip rule never compares one, and the image's currency is already the
digest of the recipe the binary embeds (`org.holosmith.binary-sha256`). A label for it would be a fifth fact with no
reader.

**The argument is kind-aware, and the shape is `images::Expectation::build_args`'.** A `Build` carries what its own
recipe declares: the base build carries all five arguments, and the proxy build the four its recipe declares, because an
argument no recipe reads is a BuildKit warning over nothing. `tests/images.rs` asserts the pair — five `--build-arg`
pairs for the base, four for the proxy, in `build_args`' order, and the extension's argument present only where its
recipe declares it.

**Why `--omit=dev` and no peer flag.** The package declares five runtime dependencies and five `peerDependencies`, and
all five peers are optional — pi's four packages and `typebox`. npm installs none of them, so the image keeps one pi
tree and the extension resolves `@earendil-works/pi-ai` and its siblings through the global tree it is installed
beside. Measured in a throwaway build of this recipe:

| measurement | result |
|---|---|
| the recipe's second `RUN`, run by hand | `added 7 packages in 2s` |
| `ls /usr/local/lib/node_modules` in that image | `@earendil-works`, `corepack`, `npm`, `pi-subagents` |
| the package's own `node_modules` | `@js-temporal`, `acorn`, `jiti`, `jsbi`, `undici`, `yaml` |
| `docker run --rm --network none --entrypoint pi <image> --version` | the version `pins/pi.txt` holds, exactly |

## D2 — `-e` names the package directory, and the words are passed per **image**, not per session

`agent::SUBAGENTS` is `/usr/local/lib/node_modules/pi-subagents` and `agent::PROGRAM` is the fixed
`["pi", "--approve", "--continue"]`. `agent::command` inserts `["-e", SUBAGENTS]` after those words when the image
carries the directory, and composes nothing else differently, so every session in one image runs one identical vector
and a session's own model and thinking never move those two words.

**This decision first got that wrong, and the gate is what found it.** The measurement it relied on was taken with a
non-interactive `pi` invocation, which answers a path that is not there with one warning and carries on. An
**interactive** pi does not: on `pi-agent:local` — a real pi and no `pi-subagents` — `pi --approve -e <that path>` prints

```text
Error: Failed to load extension "/usr/local/lib/node_modules/pi-subagents": Extension path does not exist: /usr/local/lib/node_modules/pi-subagents
Hint: Start without extensions using "pi -ne".
```

and **exits without starting the TUI**, status 0. `scripts/verify.sh`'s `case_agent_launch` measured it as a session
that reached `idle` (the "first bytes" were that error line), whose container `docker inspect` then could not find, with
the `-e` words in the session's `session.log`. So an image without the package was a session that never ran.

**The check is per image, and that is not the per-session branch this decision was avoiding.** The question is a
container's filesystem, which the host cannot read; an image either has the global package the base recipe installs or
it does not, for every session that runs it. So the backend asks the image once per image per process —
`agent::subagents_in`, `docker run --rm --network none --entrypoint test <image> -d <path>`, exit 0 is yes, cached in a
map keyed by the image beside `image_version` — and the answer is spent twice: the argv (`agent::command`) and the
launch line, whose parenthetical names it (`(pi <version>, subagents present)` / `(pi <version>, subagents absent)`) so a
session without the tool says so where an operator reads the launch. `test` rather than `sh -c`: the argv is the
question with nothing to quote, and both images measured here are Debian with coreutils (measured: `pi-agent:local`
answers 1, an image built from this recipe answers 0; `--entrypoint sh <image> -c 'test -d <path>'` answers the same
two). **A probe that cannot run degrades to absent** — no `-e`, and the session still launches — because the image's
pi-version assertion is already what refuses a broken image, and a session running without the delegation tool beats a
session that will not start.

**The rest of what `-e` does was measured, not assumed**, in the throwaway image:

- **A local path is loaded where it is, not copied.** After a load, the agent directory held `auth.json` and
  `models-store.json` and no `tmp/extensions/`: pi caches `-e` packages from **npm and git** sources there and reads a
  resolved local path as it stands.
- **The whole package loads per its `package.json` manifest**, so the argument names the directory and not
  `bundle/index.js`: `get_commands` over RPC answered 19 extension commands, the package's six prompt templates
  (`origin: package`) and its two skills. That is the tool plus the packaged material its own documentation tells a
  model to use.

**A child does not inherit it.** A subagent is a fresh pi process, and pi-subagents' own settings key
(`subagents.defaultSubagentOnlyExtensions`) is the declared way to give one an extension; this build uses neither that
nor an ambient discovery path, so a child's argv is pi's own.

## D3 — the deadlines are config keys, and the file is written on every start

`[agent] subagent_timeout_ms` (3600000) and `[agent] subagent_checkpoint_ms` (600000) are documented in
`docs/config.md`, and the binary renders them into `<pi-home>/extensions/subagent/config.json` on **every** start,
beside `models.json`, `mcp.json` and `gitconfig` — `agent::subagent_config`, called from the Docker backend's start
path. House style for a unit-bearing key is the unit in the **name** and a bare integer, which is `idle_stop_min`'s.

- **The path is pi-subagents', not the loader's**: `path.join(getAgentDir(), "extensions", "subagent",
  "config.json")`, and `getAgentDir()` is `PI_CODING_AGENT_DIR` — so `-e` does not move it. Measured: a
  `checkpointBeforeDeadlineMs` of `0` in that file fails the extension's load with its own sentence naming the key,
  and pi prints it and starts.
- **The write is unconditional.** On an image that carries no extension the file is inert. It is this machine's two
  values and not a statement about the image, and the one question D2 asks about the image is asked of the image, once,
  to decide the argv — not again here.
- **The directory holds `config.json` and nothing else**, so pi's own extension discovery, which looks one level down
  for `*.ts`, `*.js`, `*/index.ts` and `*/package.json`, matches nothing in it.

## D4 — the environment facts are `<pi-home>/AGENTS.md`, from `prompts/session.md`

pi reads `<agent dir>/AGENTS.md` as the instructions it applies in every working directory, so that one file is where a
session is told what its container is: `HS_SESSION_ID` names the session, `/work` is its own worktree on `agent/<id>`,
there is no Docker daemon and no `ssh`, and the writable paths are `/work`, `/tmp` and the agent directory. It is
written on every start from `agent::INSTRUCTIONS`, which is `include_str!` of `prompts/session.md` — the repository's
one copy, embedded for `agent::TEMPLATE`'s reason: a deployment has no `prompts/` beside the executable.

**The signal is the variable the product already sets**, `HS_SESSION_ID`, and no second one is added to the image. The
workflow half of the flow stays out of this file: it is a paragraph, and it costs context on every turn of every
session in every project.

**Amended by ADR-0183:** the file also says how a session's image is extended — an environment fact, not a flow. It is
a second short section naming `docker/Dockerfile`, the `ARG HOLOSMITH_BASE_IMAGE` / `FROM ${HOLOSMITH_BASE_IMAGE}` pair a
recipe has to start with, and the fact that a merged recipe takes effect in a new session only.

## What is not measured

- **A real session running the flow.** What this proves is that the image holds the tool, that a launch in an image
  holding it loads it, and that the rendered config is the file the extension reads. Whether a session's orchestration
  then completes a ticket is the flow's own work.
- **The tool's own behaviour under a model.** No provider call is made anywhere here: `get_commands` is answered
  without one, and the throwaway image was deleted with its tag.
- **A base image built by the deploy.** The throwaway build used this host's daemon and this recipe's text. What the
  gate measures is that the **built** `holosmith-base:<version>` carries the directory (`case_server_images`, the same
  one-question `docker run` the launch asks), and that a real start renders `AGENTS.md` and the two deadlines and
  records the delegation answer on its launch line (`case_agent_launch`).
- **`pi-subagents`' toolActivation default.** With no `toolActivation` key the extension may start a session with its
  loader command active rather than the tool itself, per its own documentation; this build renders the two deadlines
  and nothing else, so that behaviour is the package's default rather than a decision here.

## Consequences

- `AGENTS.md` records `pins/subagents.txt`, the `prompts/` directory and the argument's exception to the label rule.
- `tests/images.rs` asserts the base recipe's install, the argument's position between the two installs and the absence
  of a literal; `tests/pin_single_source.rs` holds the pin to one file; `tests/agent.rs` and `tests/container.rs` ask
  the image which argv it gets and assert the launch line against that answer, and the backend's `#[cfg(test)]` module
  asserts that a second start rewrites both files.
- `[agent]` is a config section, so it is in `config/schema.rs`'s key list and in the golden config fixture; the golden
  fixture is also where `case_agent_launch` reads the two defaults it asserts the rendered file against.
- A machine that points `base_image` at an image built by hand gets the same inert file, a session that launches
  without `-e` when that image carries no package, and a launch line that says `subagents absent` — which is the fact an
  operator needs, and the reason the line carries it.
- Bumping the extension is one edit to `pins/subagents.txt` and a rebuild of the base image.
