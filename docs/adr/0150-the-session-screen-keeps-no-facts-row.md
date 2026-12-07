# The session screen keeps no facts row, and the app links nothing to the preview

**Amended by ADR-0151:** the listener D2 deliberately left standing is gone. `preview_listen`, `preview_origin`,
`preview_upstream_port`, `crates/holosmith/src/preview.rs` and the `/<host>/<id>/*` route were deleted, so a link D2
kept out of the app would have had nothing to point at — and the block of `scripts/verify.sh`'s `case_preview` that
read the shipped bundle for the deleted link's bytes retired with the case, leaving no bundle assertion behind it.
D2's decision, that the app draws no preview link, is unchanged.

ADR-0149 took the text off the *bottom* of the session screen. This takes the one row that was left above the box: the
facts row, whose six dimmed spans ran from the machine's name (`local` on the machine running it) to `preview ↗` at the
end. After ADR-0147 the screen's subject is one terminal and its bytes; after ADR-0149 nothing sits under it. The row
above it was the last of the old screen's furniture, and six of its facts are facts an operator reads somewhere else.

The preview link goes with the row rather than being kept on its own, because it **is** a cell of that row: an anchor
with no row is a floating word. The preview listener itself is untouched — this ADR is about what the app draws.

## D1 — The facts row goes, and what each of its cells said is said elsewhere

| The row said | Where it is read now |
| --- | --- |
| `local` / the peer's name | the list, which groups its rows per machine under that name; a peer's session also says it in the pane's own sentence (`paneElsewhere`) |
| the session id | the list row's own facts line, and the address bar |
| the model | the list row |
| `thinking <level>` | the create answer, and nowhere afterwards |
| `internet on` / `off` | the create form's checkbox, and nowhere afterwards (below) |
| `active <when>` | the list row, and the badge's reason |
| `preview ↗` | D2: nowhere, deliberately |

Two of those are only ever chosen and never shown again — the thinking level and the Internet-access choice — and that
is the cost this ADR accepts: an operator who needs to know reads them where they were made, or the row they would
resume. The alternative was a facts row on a screen whose whole subject is a terminal, and the screen is a phone's.

## D2 — The app draws no preview link; the listener stays

`previewUrl`, `previewPath`, `previewOffered` and `previewShown` are deleted from `web/src/copy.ts` with their four
tests, `main.ts` no longer reads `health.preview_origin` (the field is deleted from its `Health` type; the server still
publishes it as `/api/health`'s fifth key), and `style.css` loses `.preview`.

**What is not deleted is the feature.** `preview_listen`, `preview_origin`, `preview_upstream_port`,
`crates/holosmith/src/preview.rs`, the `/<host>/<id>/*` route and the hub's forwarding are exactly as they were: a
browser that knows the URL still reaches a session's dev server, and `scripts/verify.sh`'s `case_preview` still measures
the listener's own refusals and its upgrade's `Origin` rule. What changed there is one block of assertions: it used to
read the shipped bundle for the three bytes the link was made of, and it now reads the same bundle for the two a
deleted link takes away — `preview_origin`, and the anchor's `className="preview"`.

**Rejected: deleting the listener with the link.** One client's affordance is not the evidence that a route has no
users: `preview_listen` is a config key an operator sets and a port their firewall opens, and a release that dropped it
would be a breaking change wearing a UI cleanup's clothes. If the listener is to go it is its own ADR, with the config
keys, the route, the hub's forwarding and ADR-0074/0075/0076 to answer for.

## D3 — `networkText` retires with the span that printed it

"internet on" / "internet off" was the facts row's sixth cell and had no other reader, so the function and its test go.
The rule it carried — that the phrase describes *topology* rather than a setting with a route behind it (ADR-0045) — is
still true of the create form's checkbox, and the form's own label is where it is now spelled.

## Consequences

- **`web/src/main.ts` loses 21 lines and three imports** (`hostLabel` keeps its four other readers); `copy.ts` loses
  four preview functions and `networkText`; `copy.test.ts` loses four tests and rewrites a fifth (`forwards` without
  the preview half); `style.css` loses `.preview` and keeps `.session-meta`, which is the **list** row's.
- **`case_preview` inverts one block** instead of dropping it: the deletion is measured, not assumed.
- **The bundle is 378.1 kB of JavaScript** (99.6 kB gzipped) against ADR-0149's 378.8 kB — the row, the link and the
  four rules are 0.7 kB of it.
- **A session's Internet access is no longer readable in the app.** The create form sets it, the server enforces it,
  and a phone shows it nowhere; the list row would be where a later change puts it back.

## What this does not measure

- **No browser has drawn this.** That the head row and the box fit without the facts row, and that a phone reaching a
  dev server by typing a URL it was never shown is a real workflow, are judgements about a screen and not facts the
  gate can hold (ADR-0018's rule, one screen over).
- **Whether anyone links a preview by hand.** The listener is measured; the habit is not.
