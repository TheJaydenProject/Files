// Ink saved into the PDF (Part II "PDF and books"): pdf.js's ink editor draws, and its
// save is the bytes it read plus an update holding every stroke. Only that update goes to
// Rust, which writes it after the file's first bytes, replacing the last save's update.
import type { PDFDocumentProxy } from "pdfjs-dist";

/** `viewer.ink_color`'s default, the colour Part II gives. */
export const INK_DEFAULT_COLOR = "#e5484d";
const INK_DEFAULT_WIDTH = 2;

/** A `#rrggbb` colour as pdf.js's editor takes it; a hand edit it can't read is the default. */
export function inkColorOf(hex: string): [number, number, number] {
  const match = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(hex.trim());
  if (match === null) return inkColorOf(INK_DEFAULT_COLOR);
  const part = (at: number) => Number.parseInt(match[at] ?? "0", 16);
  return [part(1), part(2), part(3)];
}

/** `viewer.ink_width` as a line width, 1 to 20; a hand edit it can't read is 2. */
export function inkWidthOf(width: number): number {
  if (!Number.isFinite(width)) return INK_DEFAULT_WIDTH;
  return Math.min(20, Math.max(1, width));
}

/** `viewer.ink_color` as the `#rrggbb` pdf.js's editor takes. */
export function inkHexOf(hex: string): string {
  return `#${inkColorOf(hex)
    .map((part) => part.toString(16).padStart(2, "0"))
    .join("")}`;
}

/** Calls `onChange` whenever a stroke is drawn, changed or undone; the return stops it. */
export function watchInk(
  doc: PDFDocumentProxy,
  onChange: () => void,
): () => void {
  // pdf.js declares the hook as null only: it is a callback it calls on each change.
  const storage = doc.annotationStorage as unknown as {
    onSetModified: (() => void) | null;
  };
  storage.onSetModified = onChange;
  return () => {
    storage.onSetModified = null;
  };
}

/**
 * pdf.js's update after the `baseSize` bytes it read, holding every stroke drawn so far.
 * Its save always starts with those bytes unchanged; anything else is refused rather than
 * written over the file.
 */
export async function inkTail(
  doc: PDFDocumentProxy,
  baseSize: number,
): Promise<Uint8Array> {
  const saved = await doc.saveDocument();
  if (saved.length < baseSize) {
    throw new Error("pdf.js's save is shorter than the PDF it read.");
  }
  return saved.slice(baseSize);
}
