import { describe, expect, test } from "bun:test";
import type { BookToken } from "../../bindings";
import { withNoScripts } from "./loader";
import {
  openBook,
  ProtectedBook,
  whyBookNotOpened,
  whyPageDidNotTurn,
} from "./open-book";
import { HOSTILE_CHAPTER, makeMobi } from "./test-books";
import type { FoliateBook } from "./vendor/foliate-js/book";

const TOKEN = "0123456789abcdef0123456789abcdef";

function tokenFor(format: BookToken["format"], size = 4096): BookToken {
  const url =
    format === "epub" || format === "cbz"
      ? `http://files-content.localhost/${TOKEN}/`
      : `http://files-file.localhost/${TOKEN}`;
  return {
    token: TOKEN,
    format,
    url,
    size,
    parts: [{ name: "OEBPS/one.xhtml", size: 100 }],
    resume: null,
    lastReadMs: null,
  };
}

describe("opening a book", () => {
  test("an EPUB's pages are guarded as foliate-js makes them", async () => {
    const target = new EventTarget();
    const made: FoliateBook = { sections: [], transformTarget: target };
    const book = await openBook(tokenFor("epub"), "novel.epub", {
      makers: { epub: async () => made },
    });
    expect(book).toBe(made);
    // foliate-js hands each page through its transformTarget: it comes back secured.
    const page = new CustomEvent("data", {
      detail: { type: "application/xhtml+xml", data: HOSTILE_CHAPTER },
    });
    target.dispatchEvent(page);
    expect(await page.detail.data).toBe(withNoScripts(HOSTILE_CHAPTER));
  });

  test("a MOBI or AZW3 with DRM is refused, saying why", async () => {
    const bytes = makeMobi("<html><body><p>One</p></body></html>", 16, 2);
    const fetcher = (async (_input: RequestInfo | URL, init?: RequestInit) => {
      const range = new Headers(init?.headers).get("Range") ?? "";
      const [, from = "0", to = "0"] = /bytes=(\d+)-(\d+)/.exec(range) ?? [];
      return new Response(bytes.slice(Number(from), Number(to) + 1), {
        status: 206,
      });
    }) as typeof fetch;
    let isOpened = false;
    const failure = await openBook(
      tokenFor("mobi", bytes.length),
      "locked.azw3",
      {
        fetcher,
        makers: {
          mobi: async () => {
            isOpened = true;
            return { sections: [] };
          },
        },
      },
    ).then(
      () => null,
      (e: unknown) => e,
    );
    // Its garbled text is never laid out.
    expect(failure).toBeInstanceOf(ProtectedBook);
    expect(isOpened).toBe(false);
    expect(whyBookNotOpened(failure)).toBe(
      "This book is protected (DRM), so Files can't read it.",
    );
    expect(whyBookNotOpened(new Error("No container"))).toBe(
      "This book couldn't be opened: No container",
    );
  });

  test("a page that doesn't turn says so, not that the book didn't open", () => {
    expect(whyPageDidNotTurn(new Error("Section 9 is missing"))).toBe(
      "The page didn't turn: Section 9 is missing",
    );
    expect(whyPageDidNotTurn("odd")).toBe("The page didn't turn: odd");
  });
});
