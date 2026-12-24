// Dictation protocol and pure rules: the endpoints' limits, status and server-frame parsing, and the one
// sanitization rule both the draft bubble and the final insertion follow. No DOM, socket or timer here, so `npm test`
// measures the wire shapes and the text rule without a browser.

export const DICTATION_TARGET_RATE = 16_000;
export const DICTATION_MAX_CHUNK_BYTES = 64 * 1024;
export const DICTATION_MAX_HOLD_MS = 300_000;
export const DICTATION_STOP_FRAME = '{"kind":"stop"}';
export const DICTATION_WORKLET_PATH = "/dictation-worklet.js";
export const DICTATION_PROCESSOR = "holosmith-dictation-capture";

export type DictationBackend = "cpu" | "vulkan" | "rocm";

export type DictationStatus = { available: boolean; backend: DictationBackend };

export type DictationFrame =
  | { kind: "partial"; text: string }
  | { kind: "final"; text: string }
  | { kind: "error"; message: string };

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isBackend(value: unknown): value is DictationBackend {
  return value === "cpu" || value === "vulkan" || value === "rocm";
}

/**
 * Read `GET /api/dictation`'s body, or `null` for anything that is not the exact shape. A status that cannot be read
 * is unavailable rather than enabled, which is why an unknown backend or missing boolean is refused here.
 */
export function parseDictationStatus(raw: unknown): DictationStatus | null {
  if (!isRecord(raw)) {
    return null;
  }
  const { available, backend } = raw;
  if (typeof available !== "boolean" || !isBackend(backend)) {
    return null;
  }
  return { available, backend };
}

/**
 * Read one server text frame: exactly one string field named `partial`, `final` or `error`. Anything else is ignored
 * by the controller, so this returns `null` rather than inventing a frame.
 */
export function parseDictationFrame(text: string): DictationFrame | null {
  let raw: unknown;
  try {
    raw = JSON.parse(text);
  } catch {
    return null;
  }
  if (!isRecord(raw)) {
    return null;
  }
  const keys = Object.keys(raw);
  if (keys.length !== 1) {
    return null;
  }
  const key = keys[0];
  const value = raw[key];
  if (typeof value !== "string") {
    return null;
  }
  if (key === "partial") {
    return { kind: "partial", text: value };
  }
  if (key === "final") {
    return { kind: "final", text: value };
  }
  if (key === "error") {
    return { kind: "error", message: value };
  }
  return null;
}

// Core `dictation::unicode_tables::FORMAT_RANGES` (Unicode 14.0.0), kept here so the browser applies the same
// General_Category Cf set as the crate rather than whatever Unicode version the browser's regexp engine carries.
const FORMAT_RANGES: readonly (readonly [number, number])[] = [
  [0x00ad, 0x00ad],
  [0x0600, 0x0605],
  [0x061c, 0x061c],
  [0x06dd, 0x06dd],
  [0x070f, 0x070f],
  [0x0890, 0x0891],
  [0x08e2, 0x08e2],
  [0x180e, 0x180e],
  [0x200b, 0x200f],
  [0x202a, 0x202e],
  [0x2060, 0x2064],
  [0x2066, 0x206f],
  [0xfeff, 0xfeff],
  [0xfff9, 0xfffb],
  [0x110bd, 0x110bd],
  [0x110cd, 0x110cd],
  [0x13430, 0x13438],
  [0x1bca0, 0x1bca3],
  [0x1d173, 0x1d17a],
  [0xe0001, 0xe0001],
  [0xe0020, 0xe007f],
];

// Rust `char::is_whitespace`'s Unicode White_Space set, including U+0085 and U+00A0, which JavaScript's `\s` omits
// or treats differently.
function isDictationWhitespace(code: number): boolean {
  return (
    (code >= 0x09 && code <= 0x0d) ||
    code === 0x20 ||
    code === 0x85 ||
    code === 0xa0 ||
    code === 0x1680 ||
    (code >= 0x2000 && code <= 0x200a) ||
    code === 0x2028 ||
    code === 0x2029 ||
    code === 0x202f ||
    code === 0x205f ||
    code === 0x3000
  );
}

// Rust `char::is_control`: General_Category Cc, both C0 and C1.
function isDictationControl(code: number): boolean {
  return code <= 0x1f || (code >= 0x7f && code <= 0x9f);
}

function isDictationFormat(code: number): boolean {
  let low = 0;
  let high = FORMAT_RANGES.length - 1;
  while (low <= high) {
    const middle = (low + high) >>> 1;
    const [start, end] = FORMAT_RANGES[middle]!;
    if (code < start) {
      high = middle - 1;
    } else if (code > end) {
      low = middle + 1;
    } else {
      return true;
    }
  }
  return false;
}

/**
 * Normalize a transcript for display and insertion exactly as core `dictation::sanitize` does: NFC first, then one
 * space for each whitespace run, control and format characters removed, and a space exposed by those removals
 * collapsed. Letters, marks, numbers, punctuation (shell punctuation included) and symbols stay; an empty or
 * whitespace-only input is the empty string.
 */
export function sanitizeDictation(text: string): string {
  let out = "";
  let pendingSpace = false;
  for (const character of text.normalize("NFC")) {
    const code = character.codePointAt(0)!;
    if (isDictationWhitespace(code)) {
      if (out !== "") {
        pendingSpace = true;
      }
    } else if (isDictationControl(code) || isDictationFormat(code)) {
      // C0/C1 controls that are not whitespace and core's Cf ranges vanish without leaving a gap.
    } else {
      if (pendingSpace) {
        out += " ";
        pendingSpace = false;
      }
      out += character;
    }
  }
  return out;
}
