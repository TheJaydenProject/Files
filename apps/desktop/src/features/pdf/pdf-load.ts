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

/** Where an answer's bytes start, from its Content-Range; null when it doesn't say. */
function startOf(answer: Response): number | null {
  const range = /^bytes (\d+)-\d+\//.exec(
    answer.headers.get("Content-Range") ?? "",
  );
  return range === null ? null : Number(range[1]);
}

/**
 * Reads parts of the document a `files-file` URL serves, with HTTP ranges. A function
 * gives the URL as it is now: a rename mints the window a new token for the new name.
 * Rust answers 16 MB at most, and pdf.js asks once for a long run of missing parts and
 * waits for all of it (final review C2): a longer part is read in several answers and
 * handed over whole.
 */
export function fetchSource(
  url: string | (() => string),
  size: number,
  fetcher: typeof fetch = fetch,
): PdfSource {
  return {
    size,
    read: async (begin, end) => {
      const out = new Uint8Array(Math.max(0, end - begin));
      let at = begin;
      while (at < end) {
        const now = typeof url === "string" ? url : url();
        const answer = await fetcher(now, {
          headers: { Range: `bytes=${at}-${end - 1}` },
        });
        // Only a part answer is the part asked for: a whole file would be the wrong bytes.
        if (answer.status !== 206) {
          throw new Error(`The PDF couldn't be read (${answer.status}).`);
        }
        const part = new Uint8Array(await answer.arrayBuffer());
        const start = startOf(answer);
        if (start !== null && start !== at) {
          throw new Error(
            `The PDF couldn't be read: bytes from ${start} came back for ${at}.`,
          );
        }
        if (part.length === 0) {
          throw new Error("The PDF couldn't be read: it ended early.");
        }
        const kept = part.subarray(0, end - at);
        out.set(kept, at - begin);
        at += kept.length;
      }
      return out;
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
  /**
   * Told once when a part can't be read after the document opened (the file deleted or
   * its drive gone): pdf.js would wait for it forever, so the document stops there.
   */
  onFailure?: (reason: unknown) => void;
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
  let isOpen = false;
  class Transport extends lib.PDFDataRangeTransport {
    override requestDataRange(begin: number, end: number): void {
      source.read(begin, end).then(
        (chunk) => this.onDataRange(begin, chunk),
        (e: unknown) => {
          // pdf.js has no way to hear of a failed part: stop it, and say why.
          if (failure === null && isOpen) options.onFailure?.(e);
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
  const done = loading.promise.then(
    (doc) => {
      isOpen = true;
      return doc;
    },
    (e: unknown) => {
      throw failure ?? e;
    },
  );
  return { task: loading, done };
}

/** The message of an error pdf.js or a read gave, or the thing itself as text. */
function messageOf(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** Why the rest of an open PDF can't be shown, as the window says it. */
export function whyReadingStopped(e: unknown): string {
  return `The rest of this PDF couldn't be read: ${messageOf(e)}`;
}

/** Why a page stays blank, as the window says it (final review I8). */
export function whyPageNotShown(page: number, e: unknown): string {
  return `Page ${page} couldn't be read: ${messageOf(e)}`;
}

/**
 * Tells `onFailure` of each page pdf.js can't get: its viewer only logs those to the
 * console, and the page stays blank.
 */
export function watchPages(
  doc: PDFDocumentProxy,
  onFailure: (page: number, reason: unknown) => void,
): void {
  const getPage = doc.getPage.bind(doc);
  doc.getPage = (page) =>
    getPage(page).catch((e: unknown) => {
      onFailure(page, e);
      throw e;
    });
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
