// Which screen an address is, and what a press on one does to history (ADR-0181).
//
// The page has three screens and one address apiece: `/` is the sessions screen, `/update` is the update screen, and
// `/sessions/<id>` or `/hosts/<host>/sessions/<id>` is one session's terminal. A press no longer loads a document —
// `main.ts` draws the address's screen in place — so the branch on the address and the rule about history are one pure
// function each, and `web/test/screens.test.ts` drives them with no DOM and no browser.
//
// Where this is **not** a router: there is no route table beyond the three screens, no matching beyond the one session
// id `copy.ts`'s `sessionIdFromPath` already reads, no nested outlet, no data cache and no dependency. What arrives is
// the rule a browser used to keep for the app: which address is which screen, and which presses are a new entry, a
// rewritten one, or nothing at all.
//
// **Its two imports carry their extension**, as `terminal.ts`'s `./viewport.ts` one does: the rule is that a module a
// node test loads directly names the file, because node's loader resolves a relative specifier as the literal path it
// is, and only Vite resolves an extensionless one. `web/test/` imports this file directly, so it is that rule's second
// instance, and `tsconfig.json`'s `allowImportingTsExtensions` is what the compiler needs to agree with both.

import { sessionIdFromPath } from "./copy.ts";
import { UPDATE_SCREEN_PATH } from "./service.ts";

/** One address's screen, carrying a session's own address when the screen is one. */
export type Screen =
  | { name: "sessions" }
  | { name: "update" }
  | { name: "session"; host: string; id: string };

/**
 * The screen an address draws.
 *
 * Anything that is neither one session's address nor `/update` is the sessions screen: the server answers the app shell
 * for every path outside `/api/` (ADR-0007), so an address from before a screen was removed still lands somewhere, and
 * `navigationOf` is what canonicalises the address it landed on.
 */
export function screenFor(path: string): Screen {
  const session = sessionIdFromPath(path);
  if (session !== null) {
    return { name: "session", host: session.host, id: session.id };
  }
  if (path === UPDATE_SCREEN_PATH) {
    return { name: "update" };
  }
  return { name: "sessions" };
}

/** What one press does: nothing, a rewritten address, or an entry of its own. */
export type Navigation = "noop" | "replace" | "push";

/**
 * What a press from one address to another does to history.
 *
 * - **`noop`** — the press is on the address the page is already at: a thumb on the bar of the screen it leads to reads
 *   nothing and pushes nothing (ADR-0161 D2).
 * - **`replace`** — the press leads to the screen already drawn, under another address. That is a stale address being
 *   canonicalised (`/computers` is the sessions screen), and a second read of the list underneath it is exactly what
 *   ADR-0161 D2 refused, so the address is rewritten and nothing is drawn.
 * - **`push`** — a screen not on show: the address becomes an entry of its own, so back and forward move between the
 *   screens the operator has seen rather than leaving the app.
 */
export function navigationOf(from: string, to: string): Navigation {
  if (from === to) {
    return "noop";
  }
  return sameScreen(screenFor(from), screenFor(to)) ? "replace" : "push";
}

function sameScreen(one: Screen, other: Screen): boolean {
  if (one.name === "session" && other.name === "session") {
    return one.host === other.host && one.id === other.id;
  }
  return one.name === other.name;
}
