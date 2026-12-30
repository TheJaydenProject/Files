// Making the book foliate-js shows from the window's token (DESIGN FR-13): each kind
// through Files' own loader, so foliate-js never reads the file itself.
import type { BookToken } from "../../bindings";
import { guardBook, makeLoader, rangeFile, unzlib } from "./loader";
import type { FoliateBook } from "./vendor/foliate-js/book";
import type { View } from "./vendor/foliate-js/view.js";

/** A new `<foliate-view>`, its element defined once foliate-js has loaded. */
export async function createBookView(): Promise<View> {
  await import("./vendor/foliate-js/view.js");
  return document.createElement("foliate-view") as View;
}

/** Why a book didn't open, in plain words. */
export function whyBookNotOpened(e: unknown): string {
  const message = e instanceof Error ? e.message : String(e);
  return `This book couldn't be opened: ${message}`;
}

/** The book `token` names, called `name`, ready for `<foliate-view>`. */
export async function openBook(
  token: BookToken,
  name: string,
): Promise<FoliateBook> {
  let book: FoliateBook;
  switch (token.format) {
    case "epub": {
      const { EPUB } = await import("./vendor/foliate-js/epub.js");
      book = await new EPUB(makeLoader(token)).init();
      break;
    }
    case "cbz": {
      const { makeComicBook } = await import(
        "./vendor/foliate-js/comic-book.js"
      );
      book = makeComicBook(makeLoader(token), { name });
      break;
    }
    case "mobi": {
      const { MOBI } = await import("./vendor/foliate-js/mobi.js");
      book = await new MOBI({ unzlib }).open(
        rangeFile(token.url, token.size, name),
      );
      break;
    }
    case "fb2": {
      // One XML document, read whole.
      const { makeFB2 } = await import("./vendor/foliate-js/fb2.js");
      const answer = await fetch(token.url);
      if (!answer.ok)
        throw new Error(`it couldn't be read (${answer.status}).`);
      book = await makeFB2(await answer.blob());
      break;
    }
  }
  if (book.transformTarget !== undefined) guardBook(book.transformTarget);
  return book;
}
