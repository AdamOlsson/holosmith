# A resume continues the conversation it left

A session's container is `holosmith pty --protocol 1 -- pi …` (ADR-0137), and a resume is one more `docker run` of that
same argv (`DockerBackend`'s `resume` → `start_container`). `agent::PROGRAM` was `pi --approve`, so every start was
pi's `SessionManager.create`: a new session file per pi process and nothing carried over. The agent finishes, the row
goes `stopped`, the operator opens the session again, and the terminal is a **brand-new conversation** — the previous
turns gone from pi's view and not only from the screen, with the session's own transcripts still sitting in its
pi-home that nothing asked for.

This record decides that **every launch carries `--continue`**, a create's as well as a resume's. It amends ADR-0135 D1
and ADR-0137's `--no-session` bullet, which said the file is what pi's own in-pane `/resume` works on and that nothing
in this build reads it. What it most directly reverses is ADR-0040's finding that a resumed session — "a new container,
a new pi process — starts with **no context**", and ADR-0039's that "a resume is a new agent process"; neither of those
files is edited, because they narrate the decision this one supersedes.

## D1 — The word is `agent::PROGRAM`'s, and it comes before the extension

`agent::PROGRAM` is `["pi", "--approve", "--continue"]`, so the launch reads

```
<helper> pty --protocol 1 -- pi --approve --continue [-e /usr/local/lib/node_modules/pi-subagents] --model <m> --thinking <t>
```

**The position is a reading and it was decided rather than discovered.** The one rule already in this tree is that the
conditional words are the image's and the row's come after them, and the tie-break kept is that `-e` stays the last of
the image's words: `--approve` and `--continue` are unconditional, `-e` is the image's answer (ADR-0155 D2), and the
row's `--model`/`--thinking` are last because they are the session's. So `--continue` is widened into the constant
rather than pushed in `command()` after the `-e` pair, and a session whose image has no extension gets
`… -- pi --approve --continue --model …`.

## D2 — Which file it continues is pi's choice, and it is the newest by mtime

`--continue` is pi's `--continue`/`-c`: `continueRecent` reads the newest top-level `*.jsonl` under
`<pi-home>/sessions/--work--/` (`--work--` is pi's encoding of the container's `/work`, built by
`getDefaultSessionDirPath`; the name is pi's and nothing in this build depends on it) and takes it. **"Newest" is
newest mtime, not "the one that was running when the stop happened."** An operator's in-pane `/resume` or `/fork`
creates a newer file, and the next container resume continues *that* — which is the answer this record chooses: the
conversation you were last in.

**Nothing here re-implements that choice.** The build passes one word and names no path, no file and no directory, so
the session's own `/resume` keeps listing every transcript in its pi-home and a fork is continued exactly as pi would
continue it. A second spelling of "newest mtime" in this tree would be this tree asserting pi's code, and it would be
wrong the day pi's rule changes; the unit test asserts instead that a pi-home full of conversations moves nothing this
build names.

## D3 — The row's model and thinking still win

`--model` and `--thinking` are after `--continue` on the same line, and pi applies an explicit `--model`/`--thinking`
over a continued session's stored model. That stays: the row is the source of truth for what a session spends, and what
pi then repaints is the conversation whose model the row has just chosen. A resumed conversation can therefore change
models mid-history, which is accepted rather than fixed — the alternative is a session that quietly runs a model the
row does not name.

## D4 — Why it is safe on a first start

Five facts about `continueRecent`, each read in the pinned pi's own source (`dist/core/session-manager.js` of the
version `pins/pi.txt` names) and each closing one way a start could have turned into something else:

- **No session file is a fresh session, not a refusal.** `findMostRecentSession` answers `null`, and the manager is
  constructed exactly as `create` would construct it. A create whose pi-home holds no session file therefore behaves
  byte for byte as today — no error, no warning, no extra row.
- **pi writes the session file lazily**, so a session stopped before pi drew anything leaves none at all, and that is
  the same fallback.
- **A file whose header cannot be read is skipped rather than fatal** — discovery is best-effort, so one corrupt
  transcript cannot stop a resume, it only cannot be the one continued.
- **A transcript cut mid-write is read up to its last whole line.** A stop is the same `rm -f` a delete is, so the
  newest transcript a resume finds can be the shape `archive.rs` already accepts — a whole prefix and a torn tail —
  and that is not a refusal: `loadEntriesFromFile` splits the file on newlines as it reads it and
  `parseSessionEntryLine` answers nothing for a line it cannot parse instead of throwing, so the torn block is dropped
  and the conversation is the prefix before it. The same load appends the newline such a tail is missing, so a resumed
  session's next entry does not land on the torn text.
- **Only top-level `*.jsonl` under that directory are candidates.** `subagent-artifacts/*.jsonl` and
  `sessions/--work--/<parent>/<child>/run-0/session.jsonl` are one directory down and are never read, so a delegation's
  children cannot hijack a resume.

`getDefaultSessionDir` creates the directory when it is absent, so a fresh pi-home needs nothing written into it first.

## What this is not

- **Not scrollback and not a transcript.** pi draws on the alternate buffer, and ADR-0159, ADR-0180 and ADR-0147 stand:
  the record stays the terminal's bytes, the pane keeps its emulator, and the emulator's `scrollback` does not grow. What
  this buys is the **conversation** — a resumed pi repaints the conversation it continued, and that is what makes the
  screen right again. A history view is not this record's subject.
- **Not a session-file read, and not a spend record.** Nothing in this build parses a transcript: the file's reader
  stays pi, and D7's removal of the spend line is untouched (ADR-0135).
- **Not a `--resume` or a picker.** `--resume` would need an operator at the container's launch, which no start has; the
  choice is pi's newest file and the operator's own in-pane `/resume` is unchanged.

## What measures it

- **`agent.rs`'s launch tests and `container.rs`'s run-args test** assert the whole vector in both shapes, so the word
  is on the line and in its place; `scripts/verify.sh`'s `case_agent_launch` asserts the same words and the whole JSON
  vector off `docker inspect`, which is the shipped artifact rather than a unit's copy.
- **`agent.rs`'s pi-home test** is what this build can own: a pi-home holding two top-level transcripts, the newer one a
  fork, and a delegation child's session file newest of all one directory down leaves the command and the launch line
  unchanged, makes `ensure_home` answer `AlreadyThere`, and leaves every one of pi's bytes and mtimes where pi put them.
  The choice of which file wins is pi's and is named in that test's comment rather than asserted.

## What this does not measure

- **That a resumed session shows its previous turns and answers with their context.** That is a container, a pi and a
  provider turn: a fact for a machine with a daemon, by hand — create a session, give it a prompt, let it finish, stop
  it, open it again, and the history is on the screen and a follow-up quotes it.
- **That a create with an empty pi-home still reaches `idle` and pi writes one session file.** Also a container's fact.
  `case_agent_launch` measures the launch and the row on a machine with a daemon, and this record's argv is one word
  added to what it already asserts; the fallback above is pi's own code, not this tree's measurement.
