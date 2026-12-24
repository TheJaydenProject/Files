import { expect, test } from "bun:test";
import {
  type Chord,
  chordFromEvent,
  formatSequence,
  type KeyEventLike,
  KeyParseError,
  parseSequence,
} from "./keys";

function ev(p: Partial<KeyEventLike>): KeyEventLike {
  return {
    key: "",
    code: "",
    ctrlKey: false,
    altKey: false,
    shiftKey: false,
    metaKey: false,
    isComposing: false,
    ...p,
  };
}

function chordOf(p: Partial<KeyEventLike>): Chord {
  const chord = chordFromEvent(ev(p));
  if (!chord) throw new Error(`no chord for ${JSON.stringify(p)}`);
  return chord;
}

test("parses a chord sequence", () => {
  expect(parseSequence("Ctrl+K V")).toEqual([
    { ctrl: true, alt: false, shift: false, win: false, key: "K" },
    { ctrl: false, alt: false, shift: false, win: false, key: "V" },
  ]);
});

test("normalises modifier order and letter case", () => {
  expect(formatSequence(parseSequence("Shift+Ctrl+a"))).toBe("Ctrl+Shift+A");
});

test("round-trips special keys", () => {
  for (const k of [
    "F24",
    "PageUp",
    "Del",
    "Esc",
    "Space",
    "ContextMenu",
    "PrtSc",
    "=",
    "-",
    "+",
    ",",
    ".",
    "[",
    "]",
    ";",
    "'",
    "/",
    "\\",
    "`",
  ]) {
    expect(formatSequence(parseSequence(`Ctrl+${k}`))).toBe(`Ctrl+${k}`);
  }
});

test("Ctrl++ is numpad plus", () => {
  expect(chordOf({ key: "+", code: "NumpadAdd", ctrlKey: true })).toEqual(
    parseSequence("Ctrl++")[0] as Chord,
  );
});

test("Ctrl+Shift+= stays distinct from Ctrl++", () => {
  expect(
    formatSequence([
      chordOf({ key: "+", code: "Equal", ctrlKey: true, shiftKey: true }),
    ]),
  ).toBe("Ctrl+Shift+=");
});

test("digits come from the physical key", () => {
  expect(
    formatSequence([
      chordOf({ key: "!", code: "Digit1", ctrlKey: true, shiftKey: true }),
    ]),
  ).toBe("Ctrl+Shift+1");
});

test("letters follow the keyboard layout", () => {
  expect(chordOf({ key: "z", code: "KeyY", ctrlKey: true }).key).toBe("Z");
});

test("ignores IME composition", () => {
  expect(
    chordFromEvent(ev({ key: "a", code: "KeyA", isComposing: true })),
  ).toBeNull();
});

test("ignores the key that starts an IME composition", () => {
  // Windows reports it as "Process" before isComposing turns true.
  expect(chordFromEvent(ev({ key: "Process", code: "KeyA" }))).toBeNull();
});

test("AltGr text is typing, not a chord", () => {
  // German AltGr+Q types @; Windows reports AltGr as Ctrl+Alt.
  const altGr = (k: string) => k === "AltGraph";
  expect(
    chordFromEvent(
      ev({
        key: "@",
        code: "KeyQ",
        ctrlKey: true,
        altKey: true,
        getModifierState: altGr,
      }),
    ),
  ).toBeNull();
});

test("Ctrl+Alt without AltGr is still a chord", () => {
  const chord = chordOf({
    key: "q",
    code: "KeyQ",
    ctrlKey: true,
    altKey: true,
    getModifierState: () => false,
  });
  expect(formatSequence([chord])).toBe("Ctrl+Alt+Q");
});

test("named keys the grammar lacks are not chords", () => {
  // Their physical position would otherwise make an unrelated chord: a French dead ^
  // sits where [ is, the Japanese half/full-width key where ` is.
  for (const [key, code] of [
    ["Dead", "BracketLeft"],
    ["HankakuZenkaku", "Backquote"],
    ["Unidentified", "KeyA"],
  ]) {
    expect(chordFromEvent(ev({ key, code, ctrlKey: true }))).toBeNull();
  }
});

test("non-Latin layouts fall back to the physical letter", () => {
  expect(chordOf({ key: "й", code: "KeyQ", ctrlKey: true }).key).toBe("Q");
});

test("rejects unknown keys", () => {
  expect(() => parseSequence("Ctrl+Banana")).toThrow(KeyParseError);
});
