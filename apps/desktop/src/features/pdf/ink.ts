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

/** The parts of pdf.js's annotation storage the ink is watched through. */
interface WatchedStorage {
  setValue(key: string, value: unknown): void;
  remove(key: string): void;
}

/**
 * Calls `onChange` whenever a stroke is drawn, changed or undone; the return stops it.
 * pdf.js's own hook (`onSetModified`) says only the first change after a save, and not
 * an undone stroke, which it takes out with `remove`: both are watched here instead.
 */
export function watchInk(
  doc: PDFDocumentProxy,
  onChange: () => void,
): () => void {
  const storage = doc.annotationStorage as unknown as WatchedStorage;
  const own = { setValue: storage.setValue, remove: storage.remove };
  storage.setValue = (key, value) => {
    own.setValue.call(storage, key, value);
    onChange();
  };
  storage.remove = (key) => {
    own.remove.call(storage, key);
    onChange();
  };
  return () => {
    storage.setValue = own.setValue;
    storage.remove = own.remove;
  };
}

/**
 * What's drawn now, as pdf.js would save it: the same twice means nothing changed in
 * between, a stroke undone included ("" when there's nothing).
 */
export function inkDrawn(doc: PDFDocumentProxy): string {
  return doc.annotationStorage.serializable.hash;
}

/** Saving the ink as the window does it: what's drawn, and writing it into the file. */
export interface InkWriter {
  /** What's drawn now (`inkDrawn`). */
  drawn(): string;
  /** Writes what's drawn now into the file; null once it's there, or why it isn't. */
  write(): Promise<string | null>;
}

/**
 * Saves ink one save at a time (final review C1): a save asked for while one runs waits
 * for it, then saves once more if anything changed meanwhile, so two saves never write
 * the file together. Nothing drawn since the file last took the ink writes nothing (I1).
 */
export class InkSaver {
  readonly #writer: InkWriter;
  /** What the file holds, as `drawn` said it when it was written. */
  #saved: string;
  #running: Promise<string | null> = Promise.resolve(null);
  #isRunning = false;
  #again = false;

  constructor(writer: InkWriter) {
    this.#writer = writer;
    this.#saved = writer.drawn();
  }

  /** Something is drawn that the file doesn't hold yet. */
  get isUnsaved(): boolean {
    return this.#writer.drawn() !== this.#saved;
  }

  /** Saves what's drawn; null once the file holds it, or why it couldn't. */
  save(): Promise<string | null> {
    if (this.#isRunning) {
      this.#again = true;
      return this.#running;
    }
    this.#running = this.#saveAll();
    return this.#running;
  }

  async #saveAll(): Promise<string | null> {
    this.#isRunning = true;
    try {
      do {
        this.#again = false;
        // Read just before writing: pdf.js takes what it saves as the write starts.
        const drawn = this.#writer.drawn();
        if (drawn !== this.#saved) {
          const why = await this.#writer.write();
          if (why !== null) return why;
          this.#saved = drawn;
        }
      } while (this.#again);
      return null;
    } finally {
      this.#isRunning = false;
    }
  }
}

/**
 * Whether a reader holds ink its file doesn't, told to Files each time that changes, so
 * quitting can ask about it (review H1): from the pen going down until the drawing is
 * committed (pdf.js gives a drawing's strokes to the document only then), and while the
 * saver says the document holds strokes no save has written (one waiting, or one
 * refused).
 */
export class InkWatch {
  readonly #tell: (unsaved: boolean) => void;
  #saver: { readonly isUnsaved: boolean } | null = null;
  #isDrawing = false;
  #told = false;

  constructor(tell: (unsaved: boolean) => void) {
    this.#tell = tell;
  }

  /** The document's saver, once one is open and can take ink; null when it's gone. */
  setSaver(saver: { readonly isUnsaved: boolean } | null): void {
    this.#saver = saver;
    this.#update();
  }

  /** The pen went down while inking. */
  drawing(): void {
    this.#isDrawing = true;
    this.#update();
  }

  /** The drawing under way was committed into the document, or held nothing. */
  committed(): void {
    this.#isDrawing = false;
    this.#update();
  }

  /** A save ended, or the document changed: told only if that changed what's unsaved. */
  checked(): void {
    this.#update();
  }

  /** Files asked this reader to save as it quits: it answers even if nothing changed. */
  report(): void {
    this.#told = this.#isUnsavedNow();
    this.#tell(this.#told);
  }

  #isUnsavedNow(): boolean {
    return this.#isDrawing || (this.#saver?.isUnsaved ?? false);
  }

  #update(): void {
    const unsaved = this.#isUnsavedNow();
    if (unsaved === this.#told) return;
    this.#told = unsaved;
    this.#tell(unsaved);
  }
}

/**
 * The window's writer: pdf.js's update after the `baseSize` bytes it read, handed to
 * `send` (which gives it to Rust); a save pdf.js can't make says why.
 */
export function pdfInkWriter(
  doc: PDFDocumentProxy,
  baseSize: number,
  send: (tail: Uint8Array) => Promise<string | null>,
): InkWriter {
  return {
    drawn: () => inkDrawn(doc),
    write: () =>
      inkTail(doc, baseSize).then(
        send,
        (e: unknown) =>
          `The ink wasn't saved: ${e instanceof Error ? e.message : String(e)}`,
      ),
  };
}

/**
 * Closes once the ink is in the file; when it can't be, tells `refused` why and leaves
 * the window open (final review I3), to keep it or close without saving.
 */
export async function saveThenClose(
  save: () => Promise<string | null>,
  close: () => void,
  refused: (why: string) => void,
): Promise<void> {
  const why = await save();
  if (why === null) close();
  else refused(why);
}

/** What a reader's close does: save the ink, close, or say why it didn't save. */
export interface ReaderCloseSteps {
  save(): Promise<string | null>;
  close(): void;
  refused(why: string): void;
}

/**
 * A reader's close, one at a time: X, Esc, Alt+F4 or Windows asking start it, and it
 * saves the ink, then closes. A close kept open (a save refused) or held by an exit
 * question that ended with Files open can start again (review H2: X did nothing after
 * the quit question's Cancel).
 */
export class ReaderClose {
  private isClosing = false;

  start(steps: ReaderCloseSteps): void {
    if (this.isClosing) return;
    this.isClosing = true;
    void saveThenClose(steps.save, steps.close, (why) => {
      this.isClosing = false;
      steps.refused(why);
    });
  }

  /** The window closed itself, and an exit question held it there: Files stayed. */
  held(): void {
    this.isClosing = false;
  }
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
