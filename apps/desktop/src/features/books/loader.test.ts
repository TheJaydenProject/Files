import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import type { BookToken } from "../../bindings";
import {
  guardBook,
  makeLoader,
  NO_SCRIPTS_META,
  rangeFile,
  unzlib,
  withNoScripts,
} from "./loader";
import { HOSTILE_CHAPTER, makeMobi } from "./test-books";
import { MOBI } from "./vendor/foliate-js/mobi.js";

const TOKEN = "0123456789abcdef0123456789abcdef";

function epubToken(): BookToken {
  return {
    token: TOKEN,
    format: "epub",
    url: `http://files-content.localhost/${TOKEN}/`,
    size: 4096,
    parts: [
      { name: "META-INF/container.xml", size: 230 },
      { name: "OEBPS/chapter 1.xhtml", size: 1200 },
      { name: "OEBPS/fonts/serif.woff2", size: 30000 },
    ],
    resume: null,
    lastReadMs: null,
  };
}

/** A fetch that records what's asked and answers from `files`, by URL. */
function fakeFetch(files: Record<string, string>) {
  const asked: string[] = [];
  const fetcher = async (input: RequestInfo | URL): Promise<Response> => {
    const url = String(input);
    asked.push(url);
    const body = files[url];
    return body === undefined
      ? new Response("", { status: 404 })
      : new Response(body, { status: 200 });
  };
  return { asked, fetcher: fetcher as typeof fetch };
}

describe("the books reader's loader", () => {
  test("epub_resources_come_from_content_tokens", async () => {
    const chapter = `http://files-content.localhost/${TOKEN}/OEBPS/chapter%201.xhtml`;
    const font = `http://files-content.localhost/${TOKEN}/OEBPS/fonts/serif.woff2`;
    const { asked, fetcher } = fakeFetch({
      [chapter]: "<html/>",
      [font]: "font bytes",
    });
    const loader = makeLoader(epubToken(), fetcher);
    expect(await loader.loadText("OEBPS/chapter 1.xhtml")).toBe("<html/>");
    const blob = await loader.loadBlob("OEBPS/fonts/serif.woff2", "font/woff2");
    expect(blob?.type).toBe("font/woff2");
    expect(await blob?.text()).toBe("font bytes");
    // Every file comes through the window's token, its name escaped part by part.
    expect(asked).toEqual([chapter, font]);
    // A name the book doesn't hold is nothing, without asking Rust.
    expect(await loader.loadText("META-INF/calibre_bookmarks.txt")).toBeNull();
    expect(asked).toHaveLength(2);
    expect(loader.getSize("OEBPS/fonts/serif.woff2")).toBe(30000);
    expect(loader.getSize("nothing")).toBe(0);
    expect(loader.entries.map((e) => e.filename)).toEqual([
      "META-INF/container.xml",
      "OEBPS/chapter 1.xhtml",
      "OEBPS/fonts/serif.woff2",
    ]);
  });

  test("a file Rust refuses is an error, not an empty page", async () => {
    const { fetcher } = fakeFetch({});
    const loader = makeLoader(epubToken(), fetcher);
    expect(loader.loadText("OEBPS/chapter 1.xhtml")).rejects.toThrow("404");
  });

  test("book_scripts_never_run", async () => {
    // 1. A section's frame never allows scripts: Chromium then runs none of the book's,
    // its script elements, handlers and javascript: links alike.
    for (const file of ["paginator.js", "fixed-layout.js"]) {
      const source = readFileSync(
        new URL(`./vendor/foliate-js/${file}`, import.meta.url),
        "utf8",
      );
      const sandboxes = [
        ...source.matchAll(/setAttribute\('sandbox', '([^']*)'\)/g),
      ].map((m) => m[1]);
      expect(sandboxes).toEqual(["allow-same-origin"]);
    }
    // 2. Each chapter says so itself too: no script, first thing in its head.
    const secured = withNoScripts(HOSTILE_CHAPTER);
    const meta = secured.indexOf(NO_SCRIPTS_META);
    // Not in the comment that names <head>: in the real head, before anything else.
    expect(meta).toBeGreaterThan(secured.indexOf("-->"));
    expect(meta).toBeGreaterThan(secured.indexOf("<html"));
    expect(secured.lastIndexOf("<head>", meta)).toBe(meta - "<head>".length);
    expect(meta).toBeLessThan(secured.indexOf("<title>"));
    expect(meta).toBeLessThan(secured.indexOf("<script>"));
    // A chapter with no head gets one; text with no html at all starts with it.
    expect(withNoScripts("<html><body onload='x()'/></html>")).toBe(
      `<html><head>${NO_SCRIPTS_META}</head><body onload='x()'/></html>`,
    );
    expect(withNoScripts("<p>bare</p>")).toBe(`${NO_SCRIPTS_META}<p>bare</p>`);
    // 3. A book's script files are never even loaded, and its chapters are secured as
    // foliate-js turns them into pages; its styles pass as they are.
    const target = new EventTarget();
    guardBook(target);
    const script = new CustomEvent("load", {
      detail: { type: "text/javascript", isScript: true, allow: true },
    });
    target.dispatchEvent(script);
    expect(script.detail.allow).toBe(false);
    const chapter = new CustomEvent("data", {
      detail: { type: "application/xhtml+xml", data: HOSTILE_CHAPTER },
    });
    target.dispatchEvent(chapter);
    expect(await chapter.detail.data).toBe(withNoScripts(HOSTILE_CHAPTER));
    const style = new CustomEvent("data", {
      detail: { type: "text/css", data: "p { color: red }" },
    });
    target.dispatchEvent(style);
    expect(await style.detail.data).toBe("p { color: red }");
  });

  test("mobi_reads_by_ranges", async () => {
    const bytes = makeMobi(
      "<html><head><guide></guide></head><body><p>One</p><mbp:pagebreak/><p>Two</p></body></html>",
      1 << 20,
    );
    const ranges: (string | null)[] = [];
    let served = 0;
    const fetcher = async (_input: RequestInfo | URL, init?: RequestInit) => {
      const range = new Headers(init?.headers).get("Range");
      ranges.push(range);
      const [, from = "0", to = "0"] =
        /bytes=(\d+)-(\d+)/.exec(range ?? "") ?? [];
      const part = bytes.slice(Number(from), Number(to) + 1);
      served += part.length;
      return new Response(part, { status: 206 });
    };
    const file = rangeFile(
      "http://files-file.localhost/t",
      bytes.length,
      "novel.mobi",
      fetcher as typeof fetch,
    );
    // MOBI 6 makes a parser and a serializer as it opens; bun has no DOM, and the
    // book's guide (read through them) is optional.
    const globals = globalThis as Record<string, unknown>;
    const saved = [globals.DOMParser, globals.XMLSerializer];
    globals.DOMParser = class {
      parseFromString() {
        return { getElementsByTagName: () => [] };
      }
    };
    globals.XMLSerializer = class {
      serializeToString() {
        return "";
      }
    };
    try {
      const book = await new MOBI({ unzlib }).open(file);
      expect(book.sections).toHaveLength(2);
    } finally {
      [globals.DOMParser, globals.XMLSerializer] = saved;
    }
    // Every read is a range, and the picture after the text is never read.
    expect(ranges.every((r) => r?.startsWith("bytes=") === true)).toBe(true);
    expect(served).toBeLessThan(bytes.length / 100);
  });

  test("a range past what one answer holds is read in several", async () => {
    const bytes = new Uint8Array(100).map((_, i) => i);
    const asked: string[] = [];
    const fetcher = async (_input: RequestInfo | URL, init?: RequestInit) => {
      const range = new Headers(init?.headers).get("Range") ?? "";
      asked.push(range);
      const [, from = "0"] = /bytes=(\d+)-/.exec(range) ?? [];
      // Rust answers 16 MB at most; here, 40 bytes.
      const part = bytes.slice(Number(from), Number(from) + 40);
      return new Response(part, { status: 206 });
    };
    const file = rangeFile("u", 100, "x.mobi", fetcher as typeof fetch);
    const read = new Uint8Array(await file.slice(10, 95).arrayBuffer());
    expect(Array.from(read)).toEqual(Array.from(bytes.slice(10, 95)));
    expect(asked).toEqual(["bytes=10-94", "bytes=50-94", "bytes=90-94"]);
    expect((await file.slice(50, 50).arrayBuffer()).byteLength).toBe(0);
  });
});
