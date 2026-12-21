# The session screen is a wide column on a precise-pointer desktop

ADR-0160 made the app one dark surface and one column: `--column: 27.5rem`, applied by `#app` to every screen, with a
bottom sheet as wide as the column and the session screen filling it (ADR-0160 D1, D4). ADR-0149 D3 then
chose an 11 px cell so that a phone's box divides into more columns and rows. The consequence on a laptop is a 440 px
strip in the middle of a wide window, a pane of roughly 59 columns (394 px of usable width at the phone's 11 px cell
once the 16 px side padding and xterm's 14 px scrollbar are taken off the 440 px column), and most of the screen
unused. The smallest-grid rule (ADR-0135 D3, ADR-0139) is not the cause: a single attached pane already constrains
nothing, so the pty takes whatever grid that pane reports. The cause is the layout's width cap, and the 11 px cell chosen for a phone.

## Decision

On a precise-pointer desktop the **session screen** is a column of at most **120 cells** at a **13 px** cell, centred,
and fluid below that width. Everything else stays the phone column.

- **Which surfaces widen.** Only the session screen — its pane, the state Box above it and the Changes section below
  it share the wide width, because a diff is the content that benefits most and two child rules for one cosmetic
  difference is complexity nobody needs. The sessions screen, the Update screen, the error notice, the seed in
  `index.html`, the three bottom sheets and the resume-failure dialog keep `--column: 27.5rem`. `#app` is the one
  parent that caps them all, so the wide cap is `#app:has(> .session-screen)` and nothing else changes; no JavaScript
  class is set for it and it cannot go stale after `replaceChildren`. A browser without `:has` would keep the phone
  column rather than break; every browser the app targets has it (evergreen since 2022).
- **Which devices widen.** `@media (hover: hover) and (pointer: fine)`: a laptop or desktop with a trackpad or mouse,
  not a phone (portrait or landscape — the app is portrait-only and no layout is designed for a short wide screen,
  ADR-0142 D5) and not a touch tablet. A narrow fine-pointer window stays fluid and simply shows fewer than 120 columns;
  it does not fall back to the phone column.
- **The cell font is a CSS value, and the wide cap is in cells.** `--cell-font` is a custom property on `:root`: `11px`
  by default (ADR-0149 D3, the phone) and `13px` inside the fine-pointer media query. `terminal.ts` reads it through
  its existing `Styles` seam in place of the `CELL_FONT_PX` constant, so the font CSS sizes for and the font the
  emulator draws with are one value. The wide cap is `calc(120ch + 14px + 32px)` — `120ch` is 120 cells of `--mono` at
  `--cell-font` (JetBrains Mono is monospaced), `14px` is xterm's default scrollbar width that FitAddon subtracts, and
  `32px` is `.session-screen`'s fixed 16 px left and right padding — applied inside `#app:has(> .session-screen)`, which
  also carries `font-family: var(--mono); font-size: var(--cell-font)` for the `ch` to resolve against.
  `.session-screen` immediately resets `font-family: var(--ui); font-size: 16px`, so the Box, Changes and terminal
  notices keep today's typography; `rem` is root-relative and unaffected. Rejected: spelling the width as
  `calc(120 * 0.6 * var(--cell-font))` using the font's advance ratio — a second copy of a font fact in CSS — and
  measuring a cell in JavaScript, which is DOM code for a value CSS already has.
- **A ceiling, not an exact promise.** With the scrollbar and padding allowance a wide laptop's available width is 120
  cells at 13 px (936 px). FitAddon floors the ratio of available width to cell width, so a real browser may still land
  at 119 from fractional metrics; the cap never allows more than 120 normally. If manual checking finds a landing below
  what the cap allows, the fix is a layout question, never a grid clamp. The node tests pin the CSS constants and the
  seam's font read; the exact landing is a browser fact, which the gate has no browser to measure (ADR-0018's rule).
- **Pointer capability is not watched while a page is open.** CSS media queries apply live, but only `terminal.ts`'s
  font size is read once at `open()`: a live pointer flip changes layout immediately while the open emulator keeps its
  open-time font until reload, so the 120-cell ceiling can be momentarily exceeded (for example 11 px cells in the wide
  box). Pointer capability is a property of the device, not of the window size, and it does not change in a normal
  session; a live font-change path would be a second resize mechanism.
- **The grid rule is untouched.** ADR-0139's smallest-attached-pane minimum still decides the session's grid: a phone
  attached beside the laptop still shrinks it and leaving gives the laptop its wide grid back, unchanged. Nothing
  withdraws a hidden tab's report. Concurrent panes are a separate question.

## Verification and consequences

- `web/test/terminal.test.ts` reads the sheet's `--cell-font` and still asserts literal expected numbers (phone `11`,
  desktop `13`, fallback `11`).
- `web/test/session-screen.test.ts` reads `style.css` with its own `block`/`media`/`declaration` helpers following
  `viewport.test.ts`'s style.css-text pattern rather than sharing that file's helper; it asserts the fine-pointer media
  query sets `--cell-font: 13px`, the `#app:has(> .session-screen)` rule caps at `calc(120ch + 14px + 32px)`, and the
  reset rule restores the UI typography on `.session-screen`.
- The phone-only path is unchanged: `:root` still sets `--cell-font: 11px`, `:root`'s `--column` is still `27.5rem`,
  and no rule outside the media query touches `#app` for any other screen.
- ADR-0160's one column and ADR-0149 D3's 11 px are amended, not repealed: the column is still the phone's width for
  every list and sheet, and 11 px remains the phone's cell; only the fine-pointer session screen has a wider column and
  a larger cell.
- No `GLOSSARY.md` change: **Pane**, **Grid**, **Box**, **Session screen** and **Sessions screen** keep their meanings;
  the wide cap is a layout fact, not vocabulary.
- No browser has drawn this yet — that the 120-cell box divides to 120 columns at 13 px and that the pane reports that
  grid on a laptop is measured by looking at a browser, not by the gate.
