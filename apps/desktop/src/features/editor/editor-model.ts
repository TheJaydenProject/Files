// What the text editor's window works out without CodeMirror (DESIGN FR-14, Part II
// "Text editor window").

/** Where Ctrl+G goes: a line (from 1), a share of the text, or a byte of the file. */
export type GoTo =
  | { kind: "line"; line: number }
  | { kind: "percent"; percent: number }
  | { kind: "byte"; offset: number };

/** Ctrl+G's box: `120` (a line), `50%` (of the way down), or `@4096` (a byte). */
export function parseGoTo(text: string): GoTo | null {
  const t = text.trim();
  const percent = /^(\d{1,3})%$/.exec(t);
  if (percent) {
    const value = Number(percent[1]);
    return value <= 100 ? { kind: "percent", percent: value } : null;
  }
  const byte = /^@(\d+)$/.exec(t);
  if (byte) return { kind: "byte", offset: Number(byte[1]) };
  if (/^\d+$/.test(t) && Number(t) >= 1)
    return { kind: "line", line: Number(t) };
  return null;
}

/**
 * Ctrl+G's `@byte` in a text the editor holds: the position of the character that byte
 * `offset` of the file falls in, counting the file's mark, its CRLF ends (the editor
 * holds LF) and its encoding's bytes a character.
 * SIMPLIFICATION: legacy encodings other than UTF-8 and UTF-16 count one byte a
 * character, which is right for the single-byte ones (windows-1252...) and close for
 * Shift_JIS or GBK; counting those exactly would mean encoding the text again.
 */
export function fileByteToPosition(
  text: string,
  offset: number,
  file: { encoding: string; bom: boolean; crlf: boolean },
): number {
  const isUtf16 = file.encoding.startsWith("UTF-16");
  const isUtf8 = file.encoding === "UTF-8";
  const markBytes = file.bom ? (isUtf8 ? 3 : 2) : 0;
  let bytes = markBytes;
  let at = 0;
  while (at < text.length) {
    const code = text.codePointAt(at) ?? 0;
    const units = code > 0xffff ? 2 : 1;
    let width: number;
    if (isUtf16) width = units * 2;
    else if (isUtf8)
      width = code < 0x80 ? 1 : code < 0x800 ? 2 : code < 0x10000 ? 3 : 4;
    else width = 1;
    // On disk an LF is CR LF: one character wide in the editor, two in the file.
    if (code === 0x0a && file.crlf) width *= 2;
    if (bytes + width > offset) return at;
    bytes += width;
    at += units;
  }
  return text.length;
}

/**
 * Whether the text being edited keeps a key press from the window's commands: typing,
 * Esc and the arrows stay with the text (and vim); a chord with Ctrl, Alt or Win, or an
 * F key, is the window's when one of its commands has it (Part II's keys are all such).
 */
export function editorKeepsKey(
  e: Pick<KeyboardEvent, "key" | "ctrlKey" | "altKey" | "metaKey">,
): boolean {
  if (e.ctrlKey || e.altKey || e.metaKey) return false;
  return !/^F(?:[1-9]|1\d|2[0-4])$/.test(e.key);
}

/**
 * The big-file view's next request: the first line from `from` up to (not including)
 * `to` that is neither read nor on its way; null when every one is. A reply may hold
 * fewer lines than asked (Rust caps its size), and the rest are asked for next.
 */
export function firstMissingLine(
  isKnown: (line: number) => boolean,
  isAsked: (line: number) => boolean,
  from: number,
  to: number,
): number | null {
  for (let line = from; line < to; line++) {
    if (!isKnown(line) && !isAsked(line)) return line;
  }
  return null;
}

const two = (n: number) => String(n).padStart(2, "0");

/** F4's timestamp: the local date and time, `2026-12-29 08:05:09`. */
export function timestamp(now: Date): string {
  return `${now.getFullYear()}-${two(now.getMonth() + 1)}-${two(now.getDate())} ${two(now.getHours())}:${two(now.getMinutes())}:${two(now.getSeconds())}`;
}

/** The window's title: `file - folder - Files` (Part II), a dot first while unsaved. */
export function editorTitle(path: string | null, isChanged: boolean): string {
  if (path === null) return "Text editor - Files";
  const parts = path.split("\\").filter((p) => p !== "");
  const name = parts.at(-1) ?? path;
  const folder = parts.at(-2);
  const title =
    folder === undefined ? `${name} - Files` : `${name} - ${folder} - Files`;
  return isChanged ? `● ${title}` : title;
}
