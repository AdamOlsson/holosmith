# The grid is the smallest attached pane's, and a text message says it

ADR-0135 D3 decided that the session's grid is the smallest attached client's and that the count of attached clients
was the answer's one input; ADR-0136 built the frame that carries a grid into the pty; ADR-0138 built the channel a
pane is and left the control-frame set empty, because a `{"resize": …}` must not be guessed out of a stream of
keystrokes and nothing yet said which grid it would carry. This ADR is the mechanism those three left open: the
frame's spelling, the rule that answers it, the two places the answer is deduplicated, and the half that is not here.

## D1 — a text message is the control frame, and its body is one JSON object

**The discriminator is the message's kind, not a byte inside it.** A binary message down is bytes the terminal
receives, a binary message up is bytes it drew, and a **text** message is the pane's grid — so a keystroke can never be
read as a frame and a frame can never be typed. No escaping, no in-band marker, no length-prefixed control prefix on a
stream whose every byte belongs to the program.

**The body is exactly `{"cols": 132, "rows": 43}`.** Two keys, both unsigned, `deny_unknown_fields`, and the object
requirement is checked rather than inherited: a struct's `Deserialize` also accepts a JSON *array* as its fields in
order, and `[132, 43]` is precisely the reading this frame must refuse, since the two numbers would land in whichever
order the struct happens to declare. Parsing goes through `serde_json::Value` for that one reason. A key this protocol
does not have, a missing key, a negative value, one a `u16` cannot hold, a document that is not an object — all of it is
one refusal with one close (`1003`) whose sentence says what a text message may be. There is no version skew to
tolerate: the web app is embedded in this binary, so a client and a server that disagree about the frame are a build
that disagrees with itself.

**A zero is not a size, and a zero is not a refusal.** A backgrounded browser reports `0 0`, and it reports it in a
frame of exactly that shape — so the dimensions are checked after the parse, and a zero column or a zero row is
*ignored*: nothing is reported, nothing is written, and the pane stays open. Closing the pane would be the wrong
answer, because the tab comes back; writing the zero would be worse, because a pty set to `0 0` is a screen the
program redraws into a black hole on its way to being unusable. **A zero does not withdraw that pane's earlier report
either**: a backgrounded pane keeps constraining the session's grid until its socket closes, which is the right
reading of "the smallest **attached** client wins" — a hidden tab is still attached, its grid returns when it closes,
and the browser half re-reports when the tab comes back.

**The bound is the message's.** `MAX_MESSAGE` is the transport's 64 KiB and this parse's as well: the text message a
pane can send is bounded before the parser sees it, and the frame is a two-keyed object rather than a document, so a
wall of noise or a deeply nested one is refused at a bounded cost.

## D2 — the smallest attached pane wins, per dimension, and the registry is the rule's one input

**The answer is the per-dimension minimum over the panes that have reported**, which is the same minimum for any number
of panes and is well defined when two clients disagree about one axis and not the other — a phone turned sideways is
wider and much shorter than a laptop's letterboxed pane, and picking either pane's pair would hand the other one an
axis it cannot show. **One client is unconstrained**: with one pane reported, its own grid is the session's, which is
also what the surviving pane gets back when the smaller one leaves.

**The registry is the input because the answer changes when the set of attached clients changes** (ADR-0135 D3's
constraint, and ADR-0014's count). So a registration reports its grid, the release recomputes, and the recomputation is
what the guard's `Drop` does — the same `Drop` that releases the count, because a leaked entry and a stale grid are the
same bug wearing two names. A pane that leaves is removed from the minimum, which is the half of the rule that gives a
laptop its window back when the phone next to it is closed.

**`None` is "no attached pane has reported", and it is not a value to write.** A session with one pane that has not
painted yet, and a session whose last pane just left, both have no grid: nothing is written, and the helper's own
default stands. That is also why the rule needs no reset frame — a pty nobody is attached to keeps the grid it has, and
the next report corrects it.

**The answer is published rather than asked for.** Each session's entry holds a `watch` that every attached pane
selects on, and a pane writes the value it **sees**, not the value it reported. Two consequences are deliberate: the
pane that reported the larger grid writes the smaller one, which is the letterbox the ticket asks for rather than a
client holding the grid it wanted; and the pane that reported nothing still learns the answer, which a read of a count
could not tell it. A value this pane has already written is skipped, against its own memory of the last grid it wrote.

**Nothing is written back to a pane that is larger than the answer**, because there is nothing to say: the pane is told
what to *write*, and the emulator that receives those dimensions is the one that shows the letterbox. A second message
saying "you are bigger than the grid" would be a value the browser has to reconcile against the one it just sent, and
the answer to a report is a frame to the pty, not a sentence back to the browser.

## D3 — no-op resizes are dropped twice: at the pane and at the helper

**The pane drops the repeat.** A window drag is not fifty frames, and a client that sends one per animation frame is
the browser half's business (D4) — but a report naming the grid the pane has already written must cost nothing at the
pty, so the pane compares against its own memory and writes nothing. That is what makes a chatty client a cost in
socket bytes and not in syscalls.

**The helper drops the pair the master already has.** Two panes of one session write the same effective grid by
construction, so the second frame names a grid the pty is already at, and so may the first frame name the default the
helper set before the program started. `Pty::resize` remembers the pair `spawn` applied and returns without a syscall
when a frame repeats it. The ticket allows either half to be the one that must exist; both are, because they are cheap
and they answer different clients: the pane's memory is per connection, and the helper's is per terminal, which is the
only place two connections meet.

**The first frame has a size, and that is not a race.** The pty starts at whatever the helper sets — 80×24, applied
with `TIOCSWINSZ` before the child starts (ADR-0136) — and never at Docker's `0 0`, because Docker hands a container
with no local terminal a `0 0` tty. A resize arriving before the program has drawn is the normal case: the frame is on
stdin whenever it arrives, the pty's grid is what the next paint reads, and there is no first-output frame for it to be
ordered against. A report that a phone's keyboard makes late is the same fact later: it is a later frame.

## D4 — the browser's half is not in this change, and the server is unharmed without it

Coalescing reports to one per animation frame, reading the grid from the emulator's FitAddon, and a phone's keyboard
changing the rows rather than scrolling the page are all the app's — `web/` has no terminal yet (ADR-0138's out-of-scope
line says so), and the module that adds one owns them.

What this change owes instead is that the server is unharmed by a client that is chatty, zero-reporting or late, and
that is exactly what D1–D3 give it: a report that changes nothing costs no syscall at the pty, a zero never becomes a
size, and a report that arrives after another is just the next value on the session's signal. A client that coalesces
nothing is slower and no less correct.

## Consequences

- **`agent::Grid` is one value wherever a grid travels**, and `agent::Terminal::resize` is the pane's verb for it —
  `Agent::resize`'s `TAG_RESIZE` frame for a launched agent, a recorded grid on a stand-in. The pair is named rather
  than positional because `TIOCSWINSZ` takes rows first and the wire frame is columns first in JSON.
- **`StreamRegistry` carries the grid**, per registration and per session, and publishes it on a `watch`. Its module doc
  is no longer only about counts, and its `StreamGuard` is the pane's handle on both: `report` for the grid this pane
  shows, `grids` for the one the session has agreed.
- **A pane's loop selects on one more thing**, and the terminal it writes is the same `agent::Terminal` a keystroke goes
  through — the frame writer's one mutex, so a grid and a keystroke cannot interleave on the helper's stdin.
- **`StandIn` records the grids it was given**, in order, because what a chatty client costs is a count of frames and a
  single "last grid" would hide it. The stub's panes stay drivable with no daemon, which is what lets the route's tests
  be facts about a socket rather than about a container.

## What this does not measure

- **No browser has sent a frame.** `web/` is untouched, so the route's tests speak the protocol: `tests/terminal.rs`
  writes text and binary messages by hand over a real socket against the real `App`, and the grid's arrival is
  `StandIn::resizes`'s answer.
- **The helper's no-op drop is measured as the *absence* of a syscall**, with a pty whose master is not a terminal:
  `TIOCSWINSZ` on it answers `ENOTTY`, so a repeated pair answering `Ok` can only be one that never reached the kernel.
  What a real kernel does with two identical winsizes — whether it signals or not — is not this test's subject.
- **Two clients are two sockets in one process**, not a phone and a laptop. What a laptop beside a phone looks like is
  an emulator's letterbox, and the emulator is not here.
- **A pty's grid under a real program** is `tests/pty.rs`'s and ADR-0136's; what a resize does to pi's screen is
  measured by looking at a terminal.
