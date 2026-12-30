// How the books reader reads a book (DESIGN FR-13, D-20): an EPUB's or comic's files one
// at a time from Rust through the window's files-content token, a MOBI in ranges through
// files-file, and every chapter told to run no script.
import type { BookToken } from "../../bindings";

/** What foliate-js's EPUB and comic book read the files inside a book through. */
export interface FoliateLoader {
  entries: { filename: string }[];
  loadText(name: string): Promise<string | null>;
  loadBlob(name: string, type?: string): Promise<Blob | null>;
  getSize(name: string): number;
}

/** A file inside the book, as files-content serves it: each part of its name escaped. */
function partUrl(base: string, name: string): string {
  return base + name.split("/").map(encodeURIComponent).join("/");
}

/**
 * Reads an EPUB's or comic's files from Rust; a name the book doesn't hold is null. A
 * name is found whatever its case, as a manifest's case needn't match the zip's
 * (final review B-4): Rust is asked for the zip's own name.
 */
export function makeLoader(
  book: BookToken,
  fetcher: typeof fetch = fetch,
): FoliateLoader {
  const parts = new Map(
    book.parts.map((p) => [p.name.toLowerCase(), p] as const),
  );
  const partOf = (name: string) => parts.get(name.toLowerCase());
  const get = async (name: string): Promise<Response | null> => {
    const part = partOf(name);
    if (part === undefined) return null;
    const answer = await fetcher(partUrl(book.url, part.name));
    if (!answer.ok) {
      throw new Error(`“${name}” couldn't be read (${answer.status}).`);
    }
    return answer;
  };
  return {
    entries: book.parts.map((p) => ({ filename: p.name })),
    loadText: async (name) => {
      const answer = await get(name);
      return answer === null ? null : answer.text();
    },
    loadBlob: async (name, type) => {
      const answer = await get(name);
      if (answer === null) return null;
      const blob = await answer.blob();
      return type === undefined ? blob : new Blob([blob], { type });
    },
    getSize: (name) => partOf(name)?.size ?? 0,
  };
}

/** A file Rust serves in ranges, shaped as the `File` foliate-js's MOBI reads. */
export interface RangeFile {
  name: string;
  size: number;
  slice(start?: number, end?: number): { arrayBuffer(): Promise<ArrayBuffer> };
}

/**
 * The book at a `files-file` URL, each `slice(start, end)` read as a range when it's
 * asked for, never the whole file. One answer holds 16 MB at most, so a longer slice
 * takes several.
 */
export function rangeFile(
  url: string,
  size: number,
  name: string,
  fetcher: typeof fetch = fetch,
): RangeFile {
  const read = async (from: number, to: number): Promise<ArrayBuffer> => {
    const out = new Uint8Array(Math.max(0, to - from));
    let at = from;
    while (at < to) {
      const answer = await fetcher(url, {
        headers: { Range: `bytes=${at}-${to - 1}` },
      });
      // Only a part answer is the part asked for: a whole file would be the wrong bytes.
      if (answer.status !== 206) {
        throw new Error(`The book couldn't be read (${answer.status}).`);
      }
      const part = new Uint8Array(await answer.arrayBuffer());
      if (part.length === 0) throw new Error("The book ended early.");
      out.set(part.subarray(0, to - at), at - from);
      at += part.length;
    }
    return out.buffer;
  };
  const clamp = (n: number) => Math.min(size, Math.max(0, n));
  return {
    name,
    size,
    slice: (start = 0, end = size) => ({
      arrayBuffer: () => read(clamp(start), clamp(end)),
    }),
  };
}

/** zlib's inflate, which a MOBI's fonts need: the browser's own. */
export async function unzlib(data: Uint8Array): Promise<Uint8Array> {
  const stream = new Blob([new Uint8Array(data)])
    .stream()
    .pipeThrough(new DecompressionStream("deflate"));
  return new Uint8Array(await new Response(stream).arrayBuffer());
}

/**
 * Whether a MOBI's or AZW3's text is encrypted (DRM): the PalmDOC header's encryption
 * field, in the database's first record. foliate-js reads it but never checks it.
 */
export async function isProtectedMobi(file: RangeFile): Promise<boolean> {
  // The record list starts at byte 78; its first entry is record 0's offset.
  const list = new DataView(await file.slice(78, 82).arrayBuffer());
  if (list.byteLength < 4) return false;
  const record = list.getUint32(0);
  const field = new DataView(
    await file.slice(record + 12, record + 14).arrayBuffer(),
  );
  return field.byteLength === 2 && field.getUint16(0) !== 0;
}

/**
 * What a book's page may run: nothing. Each section's frame carries it (foliate-js's
 * renderers, patched), whatever the book's format; each EPUB chapter says it too.
 */
export const FRAME_POLICY = "script-src 'none'; object-src 'none'";

/** What each chapter says first: no script runs here, whatever the book holds. */
export const NO_SCRIPTS_META = `<meta http-equiv="Content-Security-Policy" content="${FRAME_POLICY}"/>`;

/**
 * Just past the first `<name ...>` start tag that isn't in a comment, a CDATA section,
 * a processing instruction or a doctype (any of which may name it); -1 if none.
 */
function afterStartTag(text: string, name: string): number {
  const tags = new RegExp(
    `<!--[\\s\\S]*?-->|<!\\[CDATA\\[[\\s\\S]*?\\]\\]>|<\\?[\\s\\S]*?\\?>|<!DOCTYPE(?:[^>"'\\[]|"[^"]*"|'[^']*'|\\[[\\s\\S]*?\\])*>|<${name}(?=[\\s/>])[^>]*>`,
    "gi",
  );
  for (const match of text.matchAll(tags)) {
    if (!/^<[!?]/.test(match[0])) return match.index + match[0].length;
  }
  return -1;
}

/**
 * A page's hints to reach a server before it's asked (preconnect, dns-prefetch,
 * prefetch, preload, prerender, modulepreload): the policy doesn't cover them all, and a
 * book has no business contacting a server.
 */
const RESOURCE_HINT =
  /<link\b(?=[^>]*\brel\s*=\s*["']?[^"'>]*\b(?:preconnect|dns-prefetch|prefetch|preload|prerender|modulepreload)\b)[^>]*>/gi;

/**
 * A chapter that says no script runs in it: the policy first in its head, before
 * anything the book put there, a head made for it when it has none; and without its
 * hints to reach a server. The frame's sandbox and policy already run none.
 */
export function withNoScripts(text: string): string {
  const page = text.replace(RESOURCE_HINT, "");
  const head = afterStartTag(page, "head");
  if (head >= 0)
    return page.slice(0, head) + NO_SCRIPTS_META + page.slice(head);
  const html = afterStartTag(page, "html");
  if (html >= 0) {
    return `${page.slice(0, html)}<head>${NO_SCRIPTS_META}</head>${page.slice(html)}`;
  }
  return NO_SCRIPTS_META + page;
}

/**
 * A page's frame, as it loads: the keys pressed in it are the reader's too, and it has
 * no menu of its own (WebView2's would offer "Open link in new window").
 */
export function guardSection(
  doc: EventTarget,
  onKeyDown: (e: KeyboardEvent) => void,
): void {
  doc.addEventListener("keydown", (e) => onKeyDown(e as KeyboardEvent));
  doc.addEventListener("contextmenu", (e) => e.preventDefault());
}

/** The events foliate-js lets a reader change a book's files through. */
interface LoadDetail {
  isScript: boolean;
  allow: boolean | Promise<boolean>;
}
interface DataDetail {
  type: string;
  data: unknown;
}

/** The kinds of a book's file that are pages. */
const PAGES = new Set(["application/xhtml+xml", "text/html"]);

/**
 * Keeps a book's own scripts out, on its loader's events (`book.transformTarget`): no
 * script file is loaded, and every page says no script runs in it.
 */
export function guardBook(target: EventTarget): void {
  target.addEventListener("load", (e) => {
    const detail = (e as CustomEvent<LoadDetail>).detail;
    if (detail.isScript) detail.allow = false;
  });
  target.addEventListener("data", (e) => {
    const detail = (e as CustomEvent<DataDetail>).detail;
    if (!PAGES.has(detail.type)) return;
    detail.data = Promise.resolve(detail.data).then((data) =>
      typeof data === "string" ? withNoScripts(data) : data,
    );
  });
}
