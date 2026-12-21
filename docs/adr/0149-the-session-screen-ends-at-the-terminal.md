# The session screen ends at the terminal

**Amended by ADR-0210:** 11 px is now the phone's cell. On a precise-pointer desktop the cell is 13 px, read from a
`--cell-font` custom property rather than the `CELL_FONT_PX` constant, and the session screen is capped at 120 cells.

**Amended by ADR-0152:** the key row is gone, so the box is the last thing on the screen and nothing is drawn under it.
D2's "the key row is untouched and stays where it is" and the column order it ends in — "head, meta row, drain, the
Changes sheet, the stream's line, the pane's notice, the box, the keys" — describe the screen as it was before that
ADR.

ADR-0147 retired the transcript and made a session's record its terminal's bytes, but it left the screen's column
under the pane alone: the machine's frames block, with a placeholder that explained in a sentence what it would hold,
and the pane's own notice line. Both were what the transcript's block list had needed, and once the transcript was gone
they were a second place a screen said things the box already says — a policy stop's sentence beside the sentence the
box's head draws for the same stop, and a line of explanation under a terminal that is itself the record.

So the column loses its tail: **the terminal is the box, and the box is the last thing on the screen but for the keys
that type into it.** Nothing is drawn below the pane, and the two sentences that had a home there move to the one place
the screen already puts a sentence — above the screen it is about.

## D1 — The one frame a session's screen reads is `session.status`

The stream still carries both kinds ADR-0147 kept (D2 there): a `session.status` per transition and the disk cap's
`error`. What changes is that the page listens for one of them. `error`'s sentence is the *row's* own
`status_reason` — the same stop writes both, ADR-0069 — so the box's head already draws it in words an operator reads
on the row as well, and a block under the pane was the same fact in a second spelling. The block's `code` was kept as a
data attribute nothing read, and its measurements (`size_kib`, `limit_gb`) are for a reader of the log rather than for
a phone: the frame is still produced and still on `GET /api/sessions/{id}/events`.

What goes with it: `SESSION_ERROR`, `parseErrorFrame`, the `ErrorFrame` type, the `session-error*` rules in `style.css`
and the placeholder `article` the first frame used to remove. `StreamTarget` is two fields — the one state writer and
the line that says the machine stopped answering — and that is the whole of what `openSessionStream` needs from a
screen.

## D2 — A pane's own sentence is above the box, and the key row is the last row

The notice line is the pane's channel, not the state's: a close code, a lagging pane, a handshake the machine refused
(ADR-0138, ADR-0140), and the sentence a peer's session gets instead of a socket (ADR-0138). It keeps its element, its
id and its one writer, and it moves from `section`'s tail to the row before the box. A dropped connection therefore
reads *above* the screen it is about rather than under it, which is also where `#stream-lost` already speaks
(`STREAM_LOST`'s "what is below is the last thing it sent" stays true: below it is the terminal).

The key row (ADR-0143 D2) is untouched and stays where it is, under the pane it types into — it is a keyboard, not a
sentence, and the reason it is pinned to the bottom is the thumb rather than the reading order. So the column's order
is: head, meta row, drain, the Changes sheet, the stream's line, the pane's notice, the box, the keys.

**Rejected: the notice inside the box's head.** The box already has one writer of the state's sentence (`drawBox`) and
a latch that arbitrates between the state's and the pane's (`noticeEnded`); a third element in the same head row would
be a second paragraph to stack and a height the pane pays for twice. **Rejected: an overlay on the screen.** A
terminal's rows are what an operator reads, and a sentence drawn over them hides the record it is warning about.

## D3 — The cell is 11 px

The emulator's box is divided by a cell, so a smaller cell is not a smaller picture of the same screen — it is more
columns and more rows of the agent's own layout, which is what a phone reading a terminal wants. The library's default
is 15 px, and the pane now asks for 70% of it at the nearest integer: **11 px**, and `terminal.ts`'s `CELL_FONT_PX` is
the one spelling of it. The seam carries the number so a test can read what the pane asked for without an emulator.

## Consequences

- **Two files lose a tail and one gains a line.** `main.ts` loses `SESSION_ERROR`, `ErrorFrame`, `parseErrorFrame` and the
  frames block; `style.css` loses `.frames`, `.session-screen > .frames` and the three `.session-error*` rules;
  `terminal.ts` gains `CELL_FONT_PX` and a `fontSize` in its seam.
- **`scripts/verify.sh` swaps one needle.** `case_pwa` reads the served bundle for the elements the screens are made
  of, and `id="frames"` is not one of them any more: the needle is `id="box-screen"`, the pane's own screen.
- **`web/test/terminal.test.ts` gains one test**: the cell the pane asks for is 11, and it is a whole number of pixels,
  because a cell is what the emulator divides its box by.
- **The disk cap is still legible.** A session the cap stopped is `stopped` with `status_reason` `disk_quota`, and the
  box's head says so in `stoppedNotice`'s words — "stopped for using too much disk — nothing was deleted, clean it up
  and resume it" — with the same promise the row makes. The measurement the frame carries is the log's, and a client
  that wants it reads the stream.

## What this does not measure

- **No browser has drawn this.** That an 11-pixel cell divides the same box into more rows, that a notice above the box
  does not push the pane under its floor, and that the row of keys still fits are browser facts, and the gate has no
  browser (ADR-0018's rule, one screen over). The pane's own cases measure the emulator's bytes on a pty, not its
  cell.
- **Whether 11 px is readable on the phone it was chosen for.** The number is 70% of the library's default at the
  nearest integer, which is a rule about the change rather than a measurement of the result.
