// The terminal's own keys: the keystrokes a phone's keyboard cannot produce, and the one state that puts a control
// byte within reach of glass (ADR-0143).
//
// **Why a module rather than `main.ts`.** A row of buttons is the page's business; what a key *sends* is a rule, and
// it is the part that goes wrong in a way nobody watching the screen can see. An arrow is `ESC [ A` in a terminal's
// normal mode and `ESC O A` while a program has asked for application cursor keys — which a TUI like pi does — so the
// wrong spelling puts the two characters `OA` on the program's input instead of moving its cursor. Ctrl is the same
// problem one step further out: a phone keyboard produces letters and no control byte at all, so the row has to arm
// one and spend it. `web/test/` has no DOM and the gate has no browser (ADR-0018's rule, one screen over), so this
// file is where both rules are measured: what one press sends, and what one keystroke becomes.

/** One key of the row. */
export type KeyId = "esc" | "tab" | "ctrl" | "up" | "left" | "down" | "right" | "keyboard";

/** A key as the row draws it: what it is, what the button says, and what a screen reader calls it. */
export type KeyButton = {
  id: KeyId;
  label: string;
  name: string;
};

// The row, in the order it is drawn: Esc, Tab, Ctrl, the four arrows, and the key that asks the pane for the on-screen
// keyboard back once it has been dismissed.
//
// `label` and `name` are two facts because a glyph is not a name: a row of eight buttons whose only text is `↑` is a
// row an operator with a screen reader cannot tell apart, and `Esc` is a spelling rather than the word a reader should
// say. The order is the frequency order — an escape and a tab are the two a TUI asks for most — and it is this list's,
// so the row and its accessible names cannot drift apart.
export const KEYS: readonly KeyButton[] = [
  { id: "esc", label: "Esc", name: "Escape" },
  { id: "tab", label: "Tab", name: "Tab" },
  { id: "ctrl", label: "Ctrl", name: "Control" },
  { id: "up", label: "↑", name: "Arrow up" },
  { id: "left", label: "←", name: "Arrow left" },
  { id: "down", label: "↓", name: "Arrow down" },
  { id: "right", label: "→", name: "Arrow right" },
  { id: "keyboard", label: "⌨", name: "Show the keyboard" },
];

/**
 * The bytes one key sends, or `null` for the two keys that send none.
 *
 * Ctrl is a state rather than a keystroke (see `Ctrl`), and the keyboard's own key asks the pane for focus: neither has
 * bytes, and a caller that sent something for them would be sending the wrong thing.
 *
 * `applicationCursorKeys` is the terminal's mode read at the moment of the press and never remembered here: a program
 * sets it while it runs (`DECCKM`, which pi's TUI sets) and clears it when it exits, so a row that cached the answer
 * would be sending the mode of whatever ran last.
 */
export function sequence(id: KeyId, applicationCursorKeys: boolean): string | null {
  const cursor = applicationCursorKeys ? "\x1bO" : "\x1b[";
  switch (id) {
    case "esc":
      return "\x1b";
    case "tab":
      return "\t";
    case "up":
      return `${cursor}A`;
    case "down":
      return `${cursor}B`;
    case "right":
      return `${cursor}C`;
    case "left":
      return `${cursor}D`;
    case "ctrl":
    case "keyboard":
      return null;
  }
}

/**
 * The control byte one character is, or `null` when ASCII gives it none.
 *
 * A letter's control byte is its own position in the alphabet — `c` is `0x03`, which a terminal's line discipline
 * turns into the `SIGINT` the kernel delivers to the program, so Ctrl-C on a phone is this function and one keystroke.
 * The two punctuation marks are the ones a phone's keyboard can produce that ASCII spells a control byte with: `[` is
 * `ESC` (`0x1b`) and `?` is `DEL` (`0x7f`).
 *
 * Anything else has no control form, and a caller needs an answer for that: it is `null` rather than an empty string,
 * because "no byte applies" and "the byte that sends nothing" are different facts and only one of them is true.
 */
export function controlByte(text: string): string | null {
  // One character or nothing: a paste, an IME's composed word and a function key's escape sequence are all more than
  // one, and none of them is a chord.
  if (text.length !== 1) {
    return null;
  }
  // The letter is read as its own code unit and never through `toUpperCase`, which is a *mapping* rather than an ASCII
  // case fold: `"ß".toUpperCase()` is `"SS"` and `"ı".toUpperCase()` is `"I"`, so a check over the mapped string turns
  // two letters a German or a Turkish keyboard produces into `DC3` (which stops a terminal's output) and into Tab. Only
  // `a`–`z` and `A`–`Z` have a control form here, and each is its own position in the alphabet.
  const code = text.charCodeAt(0);
  const folded = code >= 0x61 && code <= 0x7a ? code - 0x20 : code;
  if (folded >= 0x41 && folded <= 0x5a) {
    return String.fromCharCode(folded - 0x40);
  }
  if (text === "[") {
    return "\x1b";
  }
  if (text === "?") {
    return "\x7f";
  }
  return null;
}

/**
 * The row's Ctrl, armed for one keystroke: a phone's keyboard cannot produce a control byte, so a button produces one
 * instead.
 *
 * **Armed means the next keystroke, and exactly one.** There is no key to hold on a glass keyboard, so a chord has to
 * be a state — but an arming that outlived its keystroke would quietly turn the letter after it into a control byte
 * nobody asked for. So every keystroke spends the arming, and so does every key **button**: a button sends its own
 * escape sequence, which no control byte applies to, and a row left armed under a button press would be a keyboard
 * armed for the keystroke after it.
 *
 * **A character with no control form is sent as it was typed.** Nothing is swallowed: a Ctrl that did not apply is a
 * smaller surprise than a letter that vanished, and the arming is spent either way, so the operator sees what happened
 * and can press Ctrl again.
 *
 * **The arming is announced, because it changes from two places.** The Ctrl button changes it, and so does a keystroke
 * — the common case, since that is what the arming is for — and only one of those has a button in it. A caller that
 * painted from its own press handler would therefore show an armed key after the keystroke that spent it, which is the
 * state this class's whole rule exists to prevent. So every change goes through one private setter and the change is
 * announced to anyone watching, and a paint is a watcher rather than a second writer.
 */
export class Ctrl {
  // The arming, which is this object's whole subject: read out as `armed`, written only through `set`.
  private held = false;
  private watchers: (() => void)[] = [];

  /** Whether Ctrl is armed. A caller never writes this; it watches for the change instead. */
  get armed(): boolean {
    return this.held;
  }

  /**
   * Call `listener` when the arming changes; answer with the way to stop.
   *
   * Only a real change is announced. `disarm` on an unarmed Ctrl and a keystroke with nothing armed are the same state
   * as before, and a paint of an unchanged value is work nobody asked for — which is what makes "fired exactly once per
   * change" a fact a test can hold this class to.
   */
  watch(listener: () => void): () => void {
    this.watchers.push(listener);
    return () => {
      this.watchers = this.watchers.filter((watcher) => watcher !== listener);
    };
  }

  /** The Ctrl button: arm it, or let it go. Answers whether it is armed now, which is what the button says. */
  toggle(): boolean {
    this.set(!this.held);
    return this.held;
  }

  /** One keystroke the terminal reported: the bytes to send, with whatever was armed applied and spent. */
  keystroke(text: string): string {
    const armed = this.held;
    this.set(false);
    return armed ? (controlByte(text) ?? text) : text;
  }

  /** Let the arming go: what a key button does before it sends its own sequence. */
  disarm(): void {
    this.set(false);
  }

  // The one writer. It is private so that no caller can arm or spend the arming without the watchers hearing it, and it
  // announces after the value moves, so a listener reads the state it is being told about.
  private set(armed: boolean): void {
    if (this.held === armed) {
      return;
    }
    this.held = armed;
    for (const watcher of this.watchers) {
      watcher();
    }
  }
}
