// The key grammar (DESIGN 7.6): the spelling the UI shows is the spelling config.toml
// takes, so a hand-written line matches what the Change button writes.

/** One step of a key sequence; `key` is a grammar key name such as "K", "F5" or "+". */
export interface Chord {
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  win: boolean;
  key: string;
}

export class KeyParseError extends Error {}

export type KeyEventLike = Pick<
  KeyboardEvent,
  "key" | "code" | "ctrlKey" | "altKey" | "shiftKey" | "metaKey" | "isComposing"
> &
  Partial<Pick<KeyboardEvent, "getModifierState">>;

/** Grammar names for keys identified by `KeyboardEvent.key`. */
const BY_EVENT_KEY: ReadonlyMap<string, string> = new Map([
  ["ArrowUp", "Up"],
  ["ArrowDown", "Down"],
  ["ArrowLeft", "Left"],
  ["ArrowRight", "Right"],
  ["PageUp", "PageUp"],
  ["PageDown", "PageDown"],
  ["Home", "Home"],
  ["End", "End"],
  ["Insert", "Insert"],
  ["Delete", "Del"],
  ["Backspace", "Backspace"],
  ["Enter", "Enter"],
  ["Escape", "Esc"],
  ["Tab", "Tab"],
  [" ", "Space"],
  ["ContextMenu", "ContextMenu"],
  ["PrintScreen", "PrtSc"],
]);

/**
 * Punctuation comes from the physical key, so Shift doesn't change it and Ctrl++
 * (numpad plus, as in Explorer) stays distinct from Ctrl+Shift+= on the main row.
 */
const BY_EVENT_CODE: ReadonlyMap<string, string> = new Map([
  ["Equal", "="],
  ["Minus", "-"],
  ["NumpadSubtract", "-"],
  ["NumpadAdd", "+"],
  ["Comma", ","],
  ["Period", "."],
  ["BracketLeft", "["],
  ["BracketRight", "]"],
  ["Semicolon", ";"],
  ["Quote", "'"],
  ["Slash", "/"],
  ["Backslash", "\\"],
  ["Backquote", "`"],
]);

const F_KEYS = Array.from({ length: 24 }, (_, i) => `F${i + 1}`);

/** Every key name the grammar accepts, looked up case-insensitively. */
const GRAMMAR_KEYS: ReadonlyMap<string, string> = new Map(
  [
    ..."ABCDEFGHIJKLMNOPQRSTUVWXYZ",
    ..."0123456789",
    ...F_KEYS,
    ...BY_EVENT_KEY.values(),
    ...BY_EVENT_CODE.values(),
  ].map((k) => [k.toLowerCase(), k]),
);

const MODIFIERS = ["ctrl", "alt", "shift", "win"] as const;
type Modifier = (typeof MODIFIERS)[number];

function isModifier(name: string): name is Modifier {
  return (MODIFIERS as readonly string[]).includes(name);
}

const LONE_MODIFIER_KEYS = new Set([
  "Control",
  "Shift",
  "Alt",
  "Meta",
  "AltGraph",
  "OS",
]);

/** Parses "Ctrl+K V" into chords; throws KeyParseError naming the bad part. */
export function parseSequence(text: string): Chord[] {
  const parts = text
    .trim()
    .split(/\s+/)
    .filter((p) => p !== "");
  if (parts.length === 0) throw new KeyParseError("No keys given.");
  return parts.map(parseChord);
}

function parseChord(text: string): Chord {
  // "+" is itself a key, so "Ctrl++" is Ctrl with the plus key.
  let modifierPart = "";
  let keyName = text;
  if (text.endsWith("++")) {
    modifierPart = text.slice(0, -2);
    keyName = "+";
  } else if (text !== "+") {
    const at = text.lastIndexOf("+");
    if (at !== -1) {
      modifierPart = text.slice(0, at);
      keyName = text.slice(at + 1);
    }
  }
  const key = GRAMMAR_KEYS.get(keyName.toLowerCase());
  if (key === undefined) {
    throw new KeyParseError(`"${keyName}" isn't a key name (in "${text}").`);
  }
  const chord: Chord = {
    ctrl: false,
    alt: false,
    shift: false,
    win: false,
    key,
  };
  if (modifierPart !== "") {
    for (const part of modifierPart.split("+")) {
      const name = part.toLowerCase();
      if (!isModifier(name)) {
        throw new KeyParseError(
          `"${part}" isn't a modifier (in "${text}"); use Ctrl, Alt, Shift or Win.`,
        );
      }
      chord[name] = true;
    }
  }
  return chord;
}

/** Writes chords back in the grammar, modifiers always as Ctrl, Alt, Shift, Win. */
export function formatSequence(chords: readonly Chord[]): string {
  return chords.map(formatChord).join(" ");
}

function formatChord(c: Chord): string {
  const parts: string[] = [];
  if (c.ctrl) parts.push("Ctrl");
  if (c.alt) parts.push("Alt");
  if (c.shift) parts.push("Shift");
  if (c.win) parts.push("Win");
  parts.push(c.key);
  return parts.join("+");
}

/** The chord a key press means, or null for modifier-only presses and IME input. */
export function chordFromEvent(e: KeyEventLike): Chord | null {
  // Windows reports the key that starts an IME composition as "Process", before
  // isComposing turns true.
  if (e.isComposing || e.key === "Process" || LONE_MODIFIER_KEYS.has(e.key)) {
    return null;
  }
  // AltGr, which Windows reports as Ctrl+Alt, types a character (@ on a German
  // keyboard): that is text, not a shortcut.
  if (e.getModifierState?.("AltGraph") === true && [...e.key].length === 1) {
    return null;
  }
  const key = keyOfEvent(e);
  if (key === null) return null;
  return {
    ctrl: e.ctrlKey,
    alt: e.altKey,
    shift: e.shiftKey,
    win: e.metaKey,
    key,
  };
}

function keyOfEvent(e: KeyEventLike): string | null {
  const named = BY_EVENT_KEY.get(e.key);
  if (named !== undefined) return named;
  if (/^F(?:[1-9]|1\d|2[0-4])$/.test(e.key)) return e.key;
  // Any other named key (Dead, Unidentified, the Japanese half/full-width key) has no
  // grammar name, and its physical position would make an unrelated chord.
  if ([...e.key].length > 1) return null;
  // Letters follow the layout (AZERTY's A is "A"), digits and punctuation the physical key.
  if (/^[a-z]$/i.test(e.key)) return e.key.toUpperCase();
  const digit = /^(?:Digit|Numpad)(\d)$/.exec(e.code)?.[1];
  if (digit !== undefined) return digit;
  const punctuation = BY_EVENT_CODE.get(e.code);
  if (punctuation !== undefined) return punctuation;
  // Non-Latin layouts: fall back to the physical letter.
  return /^Key([A-Z])$/.exec(e.code)?.[1] ?? null;
}
