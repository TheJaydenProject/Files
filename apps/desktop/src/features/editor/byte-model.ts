// The byte view's rows (Part II "Editor settings", Bytes group): hex in groups, the side
// column in the encoding chosen, offsets in hex or decimal, bytes coloured by kind.

export type ByteText = "ascii" | "latin1" | "utf8" | "utf16le" | "utf16be";

const hex2 = (b: number, upper: boolean) => {
  const text = b.toString(16).padStart(2, "0");
  return upper ? text.toUpperCase() : text;
};

/** A row's hex, `group` bytes to a group (`bytesgroup`). */
export function rowHex(b: Uint8Array, group: number, upper: boolean): string[] {
  const size = Math.max(1, group);
  const out: string[] = [];
  for (let at = 0; at < b.length; at += size) {
    out.push(
      Array.from(b.subarray(at, at + size), (x) => hex2(x, upper)).join(""),
    );
  }
  return out;
}

const isPrintable = (b: number) => b >= 0x20 && b <= 0x7e;

/**
 * The side column (`bytestext`), one cell a byte: a character where it starts, a blank
 * for the rest of its bytes, and a dot for a byte that is no character.
 */
export function textCells(b: Uint8Array, encoding: ByteText): string[] {
  const cells: string[] = [];
  if (encoding === "ascii" || encoding === "latin1") {
    for (const x of b) {
      const isShown = isPrintable(x) || (encoding === "latin1" && x >= 0xa0);
      cells.push(isShown ? String.fromCharCode(x) : ".");
    }
    return cells;
  }
  if (encoding === "utf16le" || encoding === "utf16be") {
    for (let at = 0; at < b.length; at += 2) {
      const lo = b[at] ?? 0;
      const hi = b[at + 1] ?? 0;
      const unit = encoding === "utf16le" ? lo | (hi << 8) : (lo << 8) | hi;
      const isShown = unit >= 0x20 && !(unit >= 0x7f && unit < 0xa0);
      cells.push(
        isShown && at + 1 < b.length ? String.fromCharCode(unit) : ".",
      );
      if (at + 1 < b.length) cells.push(" ");
    }
    return cells;
  }
  let at = 0;
  while (at < b.length) {
    const x = b[at] ?? 0;
    const width =
      x < 0x80 ? 1 : x >= 0xf0 ? 4 : x >= 0xe0 ? 3 : x >= 0xc0 ? 2 : 0;
    const piece = width === 0 ? null : b.subarray(at, at + width);
    const text =
      piece !== null && piece.length === width
        ? new TextDecoder("utf-8", { fatal: false }).decode(piece)
        : "";
    const isGood = text !== "" && !text.includes("\ufffd");
    if (width === 1) cells.push(isPrintable(x) ? String.fromCharCode(x) : ".");
    else if (isGood) {
      cells.push(text);
      for (let i = 1; i < width; i++) cells.push(" ");
    } else cells.push(".");
    at += isGood ? width : 1;
  }
  return cells;
}

/** `bytescolours`: zero, text, control, or a byte past ASCII. */
export function byteKind(b: number): "zero" | "text" | "control" | "high" {
  if (b === 0) return "zero";
  if (b >= 0x80) return "high";
  return isPrintable(b) || b === 0x09 ? "text" : "control";
}

/** An offset (`bytesoffset`): hex, eight digits at least, or decimal. */
export function offsetText(
  offset: number,
  decimal: boolean,
  upper: boolean,
): string {
  if (decimal) return String(offset);
  const text = offset.toString(16).padStart(8, "0");
  return upper ? text.toUpperCase() : text;
}

/** A hex digit typed over a byte's high or low half. */
export function typedNibble(
  byte: number,
  nibble: number,
  isHigh: boolean,
): number {
  return isHigh
    ? ((nibble & 0xf) << 4) | (byte & 0x0f)
    : (byte & 0xf0) | (nibble & 0xf);
}

/** F2 and Shift+F2: the next or previous bookmark from `at`, round the ends. */
export function nextBookmark(
  marks: readonly number[],
  at: number,
  forward: boolean,
): number | null {
  if (marks.length === 0) return null;
  const sorted = [...marks].sort((a, b) => a - b);
  if (forward) return sorted.find((m) => m > at) ?? sorted[0] ?? null;
  return [...sorted].reverse().find((m) => m < at) ?? sorted.at(-1) ?? null;
}

/** Characters the offset column and its gap take. */
const OFFSET_CHARS = 10;
/** Characters a byte takes: two hex digits and a space, and its side-column cell. */
const BYTE_CHARS = 4;

/** `byteswidth`: 8, 16, 24 or 32, or "fit": as many eights as `chars` columns hold. */
export function bytesPerRow(setting: number | string, chars: number): number {
  if (typeof setting === "number") return Math.max(1, setting);
  const fit = Math.floor((chars - OFFSET_CHARS) / BYTE_CHARS / 8) * 8;
  return Math.max(8, fit);
}
