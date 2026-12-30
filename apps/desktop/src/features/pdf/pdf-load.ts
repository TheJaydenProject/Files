// Opening a PDF with pdf.js (DESIGN D-19): the bytes come from Rust in parts, through
// the window's `files-file` token, so a 500 MB file is read only as far as the pages
// shown need (Review Focus 5); a failure says why in plain words.
import type * as PdfJs from "pdfjs-dist";
import type { PDFDocumentLoadingTask, PDFDocumentProxy } from "pdfjs-dist";

/** pdf.js itself: the browser build in the app, the Node.js one in tests. */
export type PdfLib = typeof PdfJs;

/** Where pdf.js finds the data some PDFs need (CMaps, the 14 standard fonts, decoders). */
export interface PdfAssets {
  cMapUrl: string;
  standardFontDataUrl: string;
  wasmUrl: string;
  iccUrl: string;
}

/** A document's bytes, read a part at a time: `end` is exclusive. */
export interface PdfSource {
  size: number;
  read(begin: number, end: number): Promise<Uint8Array>;
}

/** The most pdf.js asks for in one read. */
export const RANGE_CHUNK = 65536;

/**
 * Reads parts of the document a `files-file` URL serves, with HTTP ranges. A function
 * gives the URL as it is now: a rename mints the window a new token for the new name.
 */
export function fetchSource(
  url: string | (() => string),
  size: number,
  fetcher: typeof fetch = fetch,
): PdfSource {
  return {
    size,
    read: async (begin, end) => {
      const now = typeof url === "string" ? url : url();
      const answer = await fetcher(now, {
        headers: { Range: `bytes=${begin}-${end - 1}` },
      });
      // Only a part answer is the part asked for: a whole file would be the wrong bytes.
      if (answer.status !== 206) {
        throw new Error(`The PDF couldn't be read (${answer.status}).`);
      }
      return new Uint8Array(await answer.arrayBuffer());
    },
  };
}

/** The password asked for was not given. */
export class PasswordNotGiven extends Error {
  constructor() {
    super("This PDF needs its password to open.");
    this.name = "PasswordNotGiven";
  }
}

export interface OpenOptions {
  assets?: PdfAssets;
  /** Asks for the password; `wrong` after a miss. Null gives up. */
  askPassword?: (wrong: boolean) => Promise<string | null>;
}

export interface PdfOpening {
  task: PDFDocumentLoadingTask;
  done: Promise<PDFDocumentProxy>;
}

/** Starts opening `source`; `done` settles with the document or the reason it failed. */
export function openPdf(
  lib: PdfLib,
  source: PdfSource,
  options: OpenOptions = {},
): PdfOpening {
  let failure: unknown = null;
  let task: PDFDocumentLoadingTask | null = null;
  class Transport extends lib.PDFDataRangeTransport {
    override requestDataRange(begin: number, end: number): void {
      source.read(begin, end).then(
        (chunk) => this.onDataRange(begin, chunk),
        (e: unknown) => {
          // pdf.js has no way to hear of a failed part: stop it, and say why.
          failure ??= e;
          void task?.destroy();
        },
      );
    }
  }
  task = lib.getDocument({
    range: new Transport(source.size, null),
    rangeChunkSize: RANGE_CHUNK,
    // Only the parts the pages shown need: no reading ahead, no streaming the rest.
    disableAutoFetch: true,
    disableStream: true,
    enableXfa: false,
    // Its warnings about broken files reach the person through whyNotOpened instead.
    verbosity: lib.VerbosityLevel.ERRORS,
    ...options.assets,
  });
  const loading = task;
  loading.onPassword = (answer: (password: string) => void, reason: number) => {
    const wrong = reason === lib.PasswordResponses.INCORRECT_PASSWORD;
    const asked = options.askPassword?.(wrong) ?? Promise.resolve(null);
    void asked.then((password) => {
      if (password === null) {
        failure ??= new PasswordNotGiven();
        void loading.destroy();
      } else {
        answer(password);
      }
    });
  };
  const done = loading.promise.catch((e: unknown) => {
    throw failure ?? e;
  });
  return { task: loading, done };
}

/** What the password prompt says: first that one is needed, then "Wrong password". */
export function passwordPrompt(wrong: boolean): string {
  return wrong ? "Wrong password" : "This PDF needs a password.";
}

/** pdf.js's errors that mean the file itself is broken. */
const DAMAGED = new Set(["InvalidPDFException", "FormatError"]);

/** Why a PDF didn't open, as the window says it. */
export function whyNotOpened(e: unknown): string {
  if (e instanceof Error) {
    if (e instanceof PasswordNotGiven) return e.message;
    if (DAMAGED.has(e.name)) return `This PDF is damaged: ${e.message}`;
    return `This PDF couldn't be opened: ${e.message}`;
  }
  return `This PDF couldn't be opened: ${String(e)}`;
}
