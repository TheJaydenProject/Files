// Making the book foliate-js shows from the window's token (DESIGN FR-13): each kind
// through Files' own loader, so foliate-js never reads the file itself.
import type { BookToken } from "../../bindings";
import {
  type FoliateLoader,
  guardBook,
  isProtectedMobi,
  makeLoader,
  type RangeFile,
  rangeFile,
  unzlib,
} from "./loader";
import type { FoliateBook } from "./vendor/foliate-js/book";
import type { View } from "./vendor/foliate-js/view.js";

/** A new `<foliate-view>`, its element defined once foliate-js has loaded. */
export async function createBookView(): Promise<View> {
  await import("./vendor/foliate-js/view.js");
  return document.createElement("foliate-view") as View;
}

/** A book with DRM: its text is encrypted, and would show as garbage (final review B-2). */
export class ProtectedBook extends Error {
  constructor() {
    super("This book is protected (DRM), so Files can't read it.");
    this.name = "ProtectedBook";
  }
}

/** The message of an error, or the thing itself as text. */
function messageOf(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** Why a book didn't open, in plain words. */
export function whyBookNotOpened(e: unknown): string {
  if (e instanceof ProtectedBook) return e.message;
  return `This book couldn't be opened: ${messageOf(e)}`;
}

/** Why a page didn't turn, for the status line (the book is still open). */
export function whyPageDidNotTurn(e: unknown): string {
  return `The page didn't turn: ${messageOf(e)}`;
}

/** How foliate-js makes each kind of book from what Files reads. */
export interface BookMakers {
  epub(loader: FoliateLoader): Promise<FoliateBook>;
  cbz(loader: FoliateLoader, name: string): Promise<FoliateBook>;
  mobi(file: RangeFile): Promise<FoliateBook>;
  fb2(file: Blob): Promise<FoliateBook>;
}

const FOLIATE: BookMakers = {
  epub: async (loader) => {
    const { EPUB } = await import("./vendor/foliate-js/epub.js");
    return new EPUB(loader).init();
  },
  cbz: async (loader, name) => {
    const { makeComicBook } = await import("./vendor/foliate-js/comic-book.js");
    return makeComicBook(loader, { name });
  },
  mobi: async (file) => {
    const { MOBI } = await import("./vendor/foliate-js/mobi.js");
    return new MOBI({ unzlib }).open(file);
  },
  fb2: async (file) => {
    const { makeFB2 } = await import("./vendor/foliate-js/fb2.js");
    return makeFB2(file);
  },
};

export interface OpenBookOptions {
  fetcher?: typeof fetch;
  /** Stand-ins for foliate-js's makers, in tests. */
  makers?: Partial<BookMakers>;
}

/** The book `token` names, called `name`, ready for `<foliate-view>`. */
export async function openBook(
  token: BookToken,
  name: string,
  options: OpenBookOptions = {},
): Promise<FoliateBook> {
  const fetcher = options.fetcher ?? fetch;
  const makers = { ...FOLIATE, ...options.makers };
  let book: FoliateBook;
  switch (token.format) {
    case "epub":
      book = await makers.epub(makeLoader(token, fetcher));
      break;
    case "cbz":
      book = await makers.cbz(makeLoader(token, fetcher), name);
      break;
    case "mobi": {
      const file = rangeFile(token.url, token.size, name, fetcher);
      if (await isProtectedMobi(file)) throw new ProtectedBook();
      book = await makers.mobi(file);
      break;
    }
    case "fb2": {
      // One XML document, read whole.
      const answer = await fetcher(token.url);
      if (!answer.ok)
        throw new Error(`it couldn't be read (${answer.status}).`);
      book = await makers.fb2(await answer.blob());
      break;
    }
  }
  if (book.transformTarget !== undefined) guardBook(book.transformTarget);
  return book;
}
