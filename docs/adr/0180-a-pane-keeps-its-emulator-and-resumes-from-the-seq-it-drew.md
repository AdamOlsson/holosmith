# A pane keeps its emulator, and resumes from the seq it drew

ADR-0138 gave a session's screen a channel and ADR-0140 gave that channel a record, and the two together decided the one
thing this reverses: **every connection opened on the record's first chunk, and everything the browser had drawn died with
the connection.** A pane that fell behind was closed and reopened from the beginning, and a screen that stopped drawing
threw its emulator away. Come back to a session that has been alive a while and the pane churns through its whole history
before it reaches the live line; on a phone over a tailnet that is the record's bytes again, on every visit, in
`REPLAY_ROWS` pages, with nothing on the screen saying why.

Three facts, in the order they cost:

* **Leaving destroyed the pane.** A screen's teardown was `app.replaceChildren`, so the emulator, the box and the socket
  went with the screen and a return opened a fresh emulator with nothing in it. The cost is not only time: what went was
  also the view — pi draws on the alternate buffer, so the pane has no scrollback at all, and the transcript an operator
  had scrolled to died with the emulator.
* **Coming back replayed everything.** A return opened a fresh emulator and the route answered it with the session's
  recorded bytes from seq 1 — which ADR-0140 D3 chose deliberately, because a terminal's state is not reconstructible
  from less than its bytes, so there is no snapshot to send. The cost of opening a session was its whole life, and the
  record is unbounded.
* **A slow pane started over.** A pane that could not keep up was closed `1013` and reconnected up to three times, each
  attempt replaying from seq 1: a long record repeated rather than converged.

## D1 — The emulator is the page's; the socket is the screen's

A session's terminal is now one emulator and one box for as long as the page holds them, keyed by host and session id
(`main.ts`'s `keptScreens`). The box is the element the emulator was opened into, so re-parenting it into a new screen is
an `append` and not a re-open: the library is given its element once, and everything an operator can see — pi's own view,
the cursor, the screen — is inside it.

**The socket is deliberately not kept.** `sweeper` never stops a session with an attached pane (ADR-0141), so a page that
held a connection open for a screen nobody was looking at would keep every session it visited awake. That is a money rule
and not a UI rule: the emulator costs the page nothing, and the connection costs the machine a session's worth of
container. So a screen that stops drawing closes its socket *without* letting go of the emulator, and the rule that says
when the emulator goes is one pure function (`copy.ts`'s `keepsScreen`), because `main.ts` is not testable and `npm test`
is the only gate with no browser in it.

**The rule is "while the screen may draw it again".** `idle`, `running`, `stopped` and `error` are the four states whose
box draws something — the first two a live terminal, the last two its record under a sentence (ADR-0145) — and `starting`
is kept *across*, because every state it can move to is one of those four. `deleting` is the one state that lets go: the
record of a deleted session is not a screen anything comes back to. The emulator also goes with the page's own unload
(`beforeunload`, which already closed the sockets) and with a handshake the machine refused.

**Keeping it across `starting` is what fixes the report.** Entering a `stopped` session resumes it without a press
(ADR-0154), so the state path is `stopped` (the box opens a pane on the record) → `starting` (the box draws nothing) →
`idle` (a new pty). Disposing at `starting` — which the ticket's own list would have had — leaves the reported symptom
exactly where it happens: a second emulator replaying the whole record the moment the resume lands. Kept, the `idle`
connection resumes from the mark and only the new terminal's bytes are drawn.

**That path is three of the transitions, and a screen walks all of them.** A screen's stream is replayed from the
session's **whole** `session.status` log on its first connection — an absent `Last-Event-ID` is `0`, which
`stream::attach` reads as "this client has nothing" — and every frame whose state actually moved goes through
`drawBox`, so opening a screen walks the box through every transition the session has recorded, in order, on top of
the state the row is in. Each past `starting` closes the socket and keeps the emulator, and each past `idle`,
`running`, `stopped` or `error` reopens it at `?since=<mark>`, so the first moment of a screen is a close and a reopen
per recorded transition, and the mark is usually still `null` while that burst runs — it lands before any page has been
drawn — so a reopen in the middle of it is the record from zero again. The decision does not turn on that: the keeping
is what makes each reopen after the first a resume, and without it every one of them would be a second emulator
drawing the record from seq 1.

**A kept screen across a resume is not stale.** A resumed session is a new pi on the alternate buffer: it clears that
buffer on entry and repaints, and the pane's grid report is what makes it repaint at the right size. What the kept screen
held is therefore never the last thing an operator reads.

**What this buys today, said without overstating it.** Every way into a session is a page load — a row's link is an
`<a href>` and the way back is `location.assign`, and there is no `pushState`, no `popstate` and no `pageshow` — so the
map holds **one entry** in this app's life and a reload still replays from seq 1 (D4). The two paths the keeping actually
covers are both inside one page: the `1013` reconnect, and the stop → resume above. A reader must not come away thinking
page navigation got cheaper; it did not move.

**Amended by ADR-0181:** the presses are the page's now, so a row is a press and the way back is `navigate` or
`popstate`. What this paragraph decides about a *reload* stands — its pane still replays from seq 1 — and the sentence
that said there is no `pushState` and no `popstate` is the one the transition replaces: the map holds every session the
page kept, and a swap empties none of it: only the page's own end, a session that is `deleting` and a handshake the
machine refused take an entry away (D1).

## D2 — The resume point is on the wire: `?since=<seq>`, and one frame that names a seq

**`?since=<seq>`** is the page loop's first `last`, which the loop already supported: the rows at or below it are not read
at all. Absent and `0` are one value — a pane that has drawn nothing asks for the whole record — and a spelling the route
cannot read (`since=later`, `since=-1`, an unknown key) is refused with the envelope's `bad_query` rather than replayed
from zero, because replaying is the fallback that always works and is exactly the cost the parameter exists to remove.

**What a pane may resume from is only ever a seq it has *drawn*.** A binary message carries bytes and no seq, so the
channel says which seq they were: a **text** frame down, `{"seq": 132}`, exactly. That extends ADR-0138 D5's frame set,
which had one text frame in one direction — the pane's grid, upward — into one frame per direction, with the same
discriminator: binary is the terminal's bytes and nothing else, and text is a frame.

**One frame per message, not one per page.** A page is one *or more* binary messages (`REPLAY_BYTES` splits a page) and a
frame after a page would name its last seq while two of its messages were still undrawn, so a disconnect in between would
resume from a seq whose bytes the emulator never showed and the screen would be missing them. Naming each message makes
the pairing exact: the frame is the seq of the bytes immediately before it, and the client's mark advances only when the
emulator's own `write` callback — the only thing that can say "these bytes are drawn" — fires. The client holds one
message until its frame arrives and hands the pair over together (`main.ts`), so the mark is a seq whose bytes are drawn
and never one whose bytes are queued.

**What the client does with it.** A connection is opened at `?since=<mark>`, or at no query when nothing has been drawn.
So a reconnect draws the bytes it missed and nothing it already has, and the pip'd-buffer transcript an operator was
looking at survives a `1013` instead of being replaced by the session's first line.

## D3 — What this amends, by name

**ADR-0140 D3's cost sentence.** "The cost of opening a session is everything the session ever printed" becomes the cost
of opening a session **on a page that holds no emulator**: its whole history once per page, and a resume of what came
after the last seq the pane drew. The choice that paragraph defends — a replay and not a snapshot, because a terminal's
state is not reconstructible from less than its bytes — is untouched, and so is every reason it gives for the replay's
shape. What changes is only that the replay has a starting point when the browser can name one.

**ADR-0138 D5's control-frame set.** Binary is still the terminal's bytes and nothing else, and a text message up is
still the pane's grid. A text message **down** is now `{"seq": n}`, one after each message the terminal's bytes are sent
as. It is a fact and not a question: nothing answers it, and a pane that ignored it would resume from an older seq than it
is at.

## D4 — What this deliberately does not do

**It does not survive a reload.** Persisting the screen means serializing the emulator's buffer into the page's own
storage, and the buffer is the emulator's, so the way to restore it is a serialization addon — a new npm dependency, which
is a project-image rebuild (ADR-0123). A reload is a new page with an empty map and a pane that replays from seq 1; that
is the case this decision leaves where it was, and its own ticket if it ever matters.

**It does not add scrollback.** pi draws on the alternate buffer, where there is no scrollback to have: 500
alternate-buffer repaints leave `baseY = 0` and only the last frame, while the same stream on the normal buffer leaves a
scrollback with the first line intact. The record's bytes are overwrites rather than appends, so they cannot be reflowed
into a scrollback, and this must not be "fixed" by setting the emulator's `scrollback`. `ctrl+home`, `ctrl+shift+f` and
the wheel are pi's own view — which is exactly what the kept emulator gives back, because that view is never the app's to
lose.

**It does not touch the recording.** `terminal_chunks`, `READ_CHUNK` and the page loop's reads are as they were: this is
one parameter on the loop's first `last` and one frame, and a session that printed a gigabyte still stores a gigabyte.

**It does not change the grid.** An off-screen pane reports nothing new, and a zero grid is already ignored (ADR-0139), so
a hidden pane's grid cannot become the session's.

## Where it is measured

* The client's keep-or-drop rule, as a pure function, in `web/test/copy.test.ts`: the six states, and both answers of
  "is there one to keep".
* The mark, in `web/test/terminal.test.ts`: null until the emulator draws, the seq of what it drew after, and a burst of
  writes whose mark is one write behind at every point in between.
* The route, in `crates/holosmith/tests/terminal_replay.rs`: a pane that names the mark the frames gave it is handed the
  next chunk the terminal draws and **not** the record, where a pane without a mark is handed the record — the two
  assertions side by side are the difference this decision makes. `crates/holosmith/tests/terminal.rs` holds the refusals
  (`bad_query`) and the seq frame after each live chunk.
* A real pty in a container, in `scripts/verify.sh`'s `case_terminal_pane`: a pane resumes from the seq the previous
  connection's frames named, is not handed the record's beginning, and reads its own next bytes back through the pty.
  That case is a host's measurement — it needs a daemon — so a session's run says so in its last line rather than proving
  it.
