# A refusal carries its repair, and the machine hands the reader the issue

The operator's own report: *"if a promote fails, I need to launch an agent outside holosmith to fix and verify the
issue."* A refusal ended as a JSON report at `GET /api/update`, a sentence in `detail`, and a log of fourteen thousand
lines under `<data>/update.log`. `gate.failure` and the replay clause (ADR-0166, ADR-0173) put the failing line and the
command that reproduces it into that sentence, so a phone could read *what* broke — but nothing in the report said
**who** repairs it, and nothing carried the facts a session would start from.

A refusal has three classes, and only one of them is a session's to repair:

| Class | Example | Who can repair it |
| -- | -- | -- |
| a tree fact | a red case, a failing test | a session, with the case line and a replay |
| a host fact | an image fetch that did not answer (ADR-0111) | a host, by re-running |
| machine state | a stale project image (exit 3), a wrapper that never started | a host, with one verb |

This ADR records the three answers: the report carries the class, the machine does not file the issue, and no button
presses the verb.

## D1 — `gate.repair`: the class, the case, the command and the one verb

The report's `gate` object gains `repair`, one object or `null`:

```text
{"class": "tree fact" | "host fact" | "machine state" | "unattributed",
 "case":   "case_health" | null,
 "replay": "cd '/srv/holosmith-src' && scripts/verify-in-container.sh --case case_health" | null,
 "verb":   "holosmith image build holosmith --force" | null}
```

**Two fields were added by ADR-0177** — `tier`, saying which of the machine's two shapes can re-run the case, and
`tree_replay`, that tier's command — and nothing else about the object moved: the class, the case, the wrapper's
`replay` and the verb are this ADR's, and the block above is their shape.

It sits **inside `gate`** because the class is the gate's verdict: a run whose gate never ran has no gate object and
therefore no repair, and a verified gate's object is `null` in the same field. The route needed no change — it relays
the file's own JSON — and the app declares the object as one type. That last one amends ADR-0166 D3: the type declares
`gate.repair` beside `gate.failure`, for the same reason `gate.failure` is there — it is a field the screen acts on —
and the rest of the object is still the file's business.

**The class comes from the gate's ending, its exit code and `gate.failure`, and never from a second read of the log.**
One word per arm of `gate_verdict`, which is already the single translation of the wrapper's status:

| The gate | `class` |
| -- | -- |
| exit 0, verified | *(no object)* |
| exit 1, and `gate_replay` accepted the red line's name | `tree fact`, with `case` and `replay` |
| exit 1, and the line named no case or phase the gate accepts | `unattributed` |
| exit 3, the stale crate set | `machine state`, with `verb` |
| exit 4, a pinned fetch that did not answer | `host fact` |
| exit 2, 125, 126, 127, 137 — the wrapper refused, `docker run`'s own codes, a kernel kill | `machine state` |
| any other status | `unattributed` |

`unattributed` is the fourth word and it is not a fifth class: it says **this run cannot say whose the refusal is**, and
it exists because a red gate log can carry a compile error, a panicking test whose block names no case, or a status no
layer of this tree wrote. A class invented for those would be a guess; the sentence each of them already earns — the
log is the account — stays the answer, and the object says so instead of offering work to the wrong actor.

`case` is the name **the gate accepted**, not the first word of the line: `FAIL case_health-health/no_cors` names an
assertion's label and no case, so the object's `case` and `replay` are `null` for it even though the line is red. The
derivation ADR-0173's D4 described, now `gate_replay`, sets the command as well as composing the sentence, and
`machine_state_verb` is the one spelling of `holosmith image build holosmith --force` — the exit-3
sentence quotes it and `verb` carries it. Both are globals the caller reads rather than printed text: a command
substitution runs in a subshell, so the fields a report needs beside the sentence would be lost with it. `detail` is
unchanged in shape and in bytes for every ending it already had: one sentence, now written beside a field instead of
only in prose, because `curl` and `deploy.log` read the sentence and the app reads the field.

## D2 — the machine does not file the issue; the app hands the reader one

The tree-fact class's next actor is a session, and a session starts from a Linear issue. **The machine does not file
it.** Three facts decide that:

- **The artifact has no HTTPS client of its own.** Every `https` in this binary is one `openssl s_client` child, in
  three modules — `relay.rs`'s for the proxies (ADR-0048, ADR-0071), `forward.rs`'s for the hub's forwarded request and
  `hosts/probe.rs`'s for the host probe — so a Linear write would be a fourth child plus a retry policy, never a call:
  a TLS stack and a new dependency in a static artifact that deliberately has none.
- **The tool key is the MCP proxy's.** `[linear] mcp` makes a session's own tool call reach Linear through `hs_mcp`
  (ADR-0157, ADR-0099); spending that key for a server's write would be a second consumer of a credential scoped to
  another actor, with no session to attribute the write to.
- **A writer needs three answers this block does not carry**: dedupe and idempotence (a re-run of the same refusal is
  the same issue), a project selector (this block is this repository's), and what a machine with `[linear] mcp = off`
  does — refuse the gate? file nothing? No existing mechanism answers those, and a writer that guessed would be a new
  failure mode in the one path whose job is to report one.

So the **app** composes the issue from the report's own fields — a title naming the candidate and the failing case, and
a body carrying the commit and tag, the gate's failing line, the replay command and the log's path — and draws it in
the update screen's detail block. Filing is one paste from the phone. `web/src/service.ts` owns the words and the
composition (`repairBlockText`, `issueBlockText`); `web/src/main.ts` gained no node, because the block is the last part
of the text it already draws, and its two other shapes — a host fact's sentence, a machine-state repair's verb and what
running it does — are the same field's other arms. A report with no `repair` (an older release's job), a verified gate,
a class this build does not know and a machine with no report at all (a hub) draw exactly what they drew before.

**What would reopen this:** a server with an HTTPS client of its own, a key scoped to it rather than to a session's
tool call, and a dedupe rule keyed on something the report already holds — the candidate commit and the failing line
are the obvious pair. With those three, the machine filing the issue becomes a smaller change than the screen's
composition is today.

## D3 — no button presses the verb

`gate.repair.verb` is drawn as a line with what running it does: it rebuilds this project's image from the candidate's
lock, it takes minutes, it needs this machine's daemon, and it is a host act rather than the update. It is not a
button, and the reason is a write rather than a screen:

- the verb is `holosmith image build holosmith --force` — **a second writer of the image tag** the promotion's own
  transient unit races to compose from the same tree, and two builds of one tag under two locks is exactly the state
  the promotion's own `images` phase exists to keep single (ADR-0124);
- `serve` has **no job to poll** for it: the update's progress is the report file a transient unit writes, and a build
  started by a route would have neither a report nor a unit whose output the app already reads, so the screen would
  have to invent a second kind of job for one command;
- and it is still a host act. The decision this block records is that the operator runs it, on the machine, with the
  command in front of them — the same way `detail` already asks them to run `cargo fetch --locked` and the build.

If a later change makes `serve` able to own a build job with a report of its own, the button is that change's to add;
nothing in this one forecloses it.

## D4 — what is measured where

- **`case_deploy_with_gate`** is where the class is measured against every status the wrapper can answer: its table of
  eight non-zero statuses gained a class column (and the exit-3 row its verb), and each red-line arm asserts the object
  its line earns — a case's, a phase's, and the two that name nothing (`unattributed`) — while the green arm and the
  second promotion assert `null`. That case's `read_report.py` reads `gate.repair` and its five fields, and its
  `assert_report` now requires the key.
- **`case_web_update`** measures the half the file cannot: a refused press whose stand-in gate exits 1 with a real
  `FAIL <case>/<assertion>` line comes back out of `GET /api/update` with the class, the case and the replay command —
  compared as one value, not as a serialization, because the route orders the object's keys — and its `detail` quotes
  the line and names the command; the verified arm asserts `"repair":null`; and a hub boot asserts `403
  update_disabled` in the role's own sentence, which is the answer a machine that cannot run any of it gives.
- **`http::update`'s unit tests** assert the object crosses the relay as the file wrote it.
- **`npm test`** is the only gate that sees the words: the three states (a tree fact's issue block, a host fact's
  sentence, a machine-state repair's verb and what running it does), `unattributed`, a class this build does not know,
  a report carrying no `repair` at all, and a machine with no report — a hub — drawing no block.
- **Not measured cheaply**: a real refusal's class over a real gate's fourteen-thousand-line log. Only a full
  `scripts/verify.sh` run measures the two cases above, and the stand-ins are what make them cheap: the gate's red line
  is the same shape the real one prints, and the vocabulary `gate_replay` asks is a stand-in `scripts/verify.sh` whose
  two answers are the real gate's.
