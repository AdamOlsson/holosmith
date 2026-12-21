// Which screen an address is, and what a press on one does to history (ADR-0181).
//
// The page has four screens: `/` is the sessions screen, `/sessions/<id>` is one session's terminal, `/retrospective`
// is the retrospective list, and `/retrospective/<stamp>` is one report (ADR-0211). A press no longer loads a
// document — `main.ts` draws the address's screen in place — so the branch on the address and the rule about history
// are one pure function each, and `web/test/screens.test.ts` drives them with no DOM and no browser. Retired
// addresses (the old update screen, machine-qualified session paths, `/computers`) and invalid report stamps fall back
// to the sessions screen.
//
// Where this is **not** a router: there is no route table beyond the four screens, no matching beyond the one session
// id `copy.ts`'s `sessionIdFromPath` reads and the one stamp `copy.ts`'s `retroStampFromPath` reads, no nested outlet,
// no data cache and no dependency. What arrives is the rule a browser used to keep for the app: which address is which
// screen, and which presses are a new entry, a rewritten one, or nothing at all.
//
// **Its two imports carry their extension**, as `terminal.ts`'s `./viewport.ts` one does: the rule is that a module a
// node test loads directly names the file, because node's loader resolves a relative specifier as the literal path it
// is, and only Vite resolves an extensionless one. `web/test/` imports this file directly, so it is that rule's second
// instance, and `tsconfig.json`'s `allowImportingTsExtensions` is what the compiler needs to agree with both.

import { retroStampFromPath, sessionIdFromPath } from "./copy.ts";

/** One address's screen, carrying a session's id or a report's stamp when the screen is one. */
export type Screen =
  | { name: "sessions" }
  | { name: "session"; id: string }
  | { name: "retrospective" }
  | { name: "report"; stamp: string };

/**
 * The screen an address draws.
 *
 * Anything that is not one session's address is the sessions screen: the server answers the app shell for every path
 * outside `/api/` (ADR-0007), so an address from before a screen was removed still lands somewhere, and `navigationOf`
 * is what canonicalises the address it landed on.
 */
export function screenFor(path: string): Screen {
  const id = sessionIdFromPath(path);
  if (id !== null) {
    return { name: "session", id };
  }
  if (path === "/retrospective" || path === "/retrospective/") {
    return { name: "retrospective" };
  }
  const stamp = retroStampFromPath(path);
  if (stamp !== null) {
    return { name: "report", stamp };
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
    return one.id === other.id;
  }
  if (one.name === "report" && other.name === "report") {
    return one.stamp === other.stamp;
  }
  return one.name === other.name;
}
