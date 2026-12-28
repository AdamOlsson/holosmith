# The session screen draws no chrome and no keys

**Amended by ADR-0217:** the session screen gains one transient, non-interactive top indicator over the terminal while
dictation is listening. No persistent chrome, key row, header or facts row returns; the empty-chrome rule stands
outside that listening-only overlay.

**Amended by ADR-0153:** the header this ADR leaves standing is gone from the session screen too, so D1's "the way back
is the header's" describes a screen that no longer draws one: the way back is a drag from the left edge. The header's
*Sessions* link is still there on every other screen, and the argument below about the back link being a second
spelling of it is what made removing the whole header the smaller change.

ADR-0143 made the session screen a page around a terminal: one head row with a back link, the project's name and the
state badge; the box; and a row of keys under it. ADR-0149 kept that row as the screen's last one and ADR-0150 took the
facts row above the box. What was left above the terminal was a back link and two facts, and what was left below it was
a keyboard. This removes both: the screen is the Changes sheet, the box, and the lines that say what a pane or the
machine is doing — nothing above the box, nothing below it.

## D1 — The head goes, and the way back is the header's

**Both facts the head carried are already on the screen.** The **project's name** is the row's, and the row is where the
operator arrived from; the **state badge** belongs to a box that draws the sentence of every state with no terminal
behind it (ADR-0145), and the only two states without a sentence — `idle` and `running` — are exactly the two whose fact
is the terminal drawing in. The stream's `session.status` frame patches the box alone now, which is the same one writer
it patched before, minus a node.

**The back link was a second spelling of the header's.** `navLinks` draws a *Sessions* link on every path that is not
`/`, a session's own path included, so the screen already had its way out at the top of the page. The screen's own link
was 44 pixels of fixed chrome above a terminal on the phone with the least vertical room, and it carried a `blur()`
before navigating for iOS's visual viewport — which every other link off this screen (the header's own) never had. With
the link gone the behaviour is uniform: leaving the page is a document navigation and the focus goes with the document.

**Rejected: keeping the badge and hiding the rest of the head.** A screen that draws `idle` over a live terminal says
the one thing the terminal is already saying, and the box is where the screen's state sentences live.

## D2 — The key row and `keys.ts` go, and the pane's seam loses the three functions they needed

The row was the phone's only way to send Esc, Tab, the four arrows and a control byte, so this is a capability given up
rather than a rearrangement: what types into a session now is a hardware keyboard or a phone keyboard that has those
keys. The row's rules are not left behind as a module nothing calls — they go with the buttons.

- **Deleted whole:** `web/src/keys.ts` (`KEYS`, `KeyId`, `sequence`, `controlByte`, `Ctrl`) and
  `web/test/keys.test.ts`; `main.ts`'s `keyRow` and its imports; the Ctrl arm-and-spend branch in the pane's `onData`,
  so a keystroke goes up as the bytes the emulator reported and unchanged.
- **The presentation argument goes with the row.** `showScreen`'s `sentenceOwned` and `giveUpScreen`'s parameter existed
  only to keep the keys invisible where they had nothing to type into; the box's own `[hidden]` is the whole rule now.
- **The seam is six functions, not nine.** `blur`, `input` and `applicationCursorKeys` were the back link's and the key
  presses' (`web/src/terminal.ts`, `web/test/terminal.test.ts`). `focus` stays: a tap on the pane is how a phone asks for
  its keyboard, which is the one input affordance the screen still has.
- **`style.css` loses** `.key-row`, both `.terminal-key` rules and `.session-screen .session-head`. `.back` stays,
  because `awayScreen` — a machine that did not answer — draws no terminal and keeps the way back.

**Rejected: hiding the row with CSS.** A hidden row is a module, a test file and a branch in the pane's keystroke path
kept for a screen nothing draws, and the next reader would have to find out whether it is hidden or gone.

## Consequences

- **The bundle shrinks:** 392.9 kB of JavaScript (104.5 kB gzipped) and 13.6 kB of CSS become 375.7 kB (98.8 kB
  gzipped) and 11.8 kB.
- **`npm test` goes from 128 tests to 112**: the fourteen `keys.test.ts` tests and the two `terminal.test.ts` tests for
  the key press, the keyboard let-go and the cursor-key mode.
- **`scripts/verify.sh` needs no change.** Its session-screen needles are `id="terminal"` and `id="box-screen"`, and
  both nodes stay; it asserts no key row and no back link.
- **The gate still proves nothing about this screen's layout.** `case_terminal_pane` drives the pane's WebSocket and the
  emulator's bytes; the column above and below the box is a browser fact.

## What this does not measure

- **No browser has drawn the screen without these rows.** That the box gains the head's and the row's height, that the
  header's *Sessions* link is as reachable with a thumb as the 44-pixel back link was, and that nothing was relying on
  the badge being in the document are facts a browser would show and the gate cannot.
- **Whether a phone keyboard can reach Esc, Tab and the arrows at all.** The row existed because the answer is no for
  most soft keyboards, and the answer did not change because the row did.
