import { describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import type { BookToken } from "../../bindings";
import {
  FRAME_POLICY,
  guardBook,
  guardSection,
  isProtectedMobi,
  makeLoader,
  NO_SCRIPTS_META,
  rangeFile,
  unzlib,
  withNoScripts,
} from "./loader";
import { HOSTILE_CHAPTER, makeMobi } from "./test-books";
import { makeComicBook } from "./vendor/foliate-js/comic-book.js";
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
    // 1. A section's frame never allows scripts and carries the policy that runs none,
    // in both renderers, so every format's pages have both (an EPUB's, a MOBI's, an
    // FB2's, a comic's): Chromium then runs none of the book's script elements, handlers
    // and javascript: links.
    const vendor = new URL("./vendor/foliate-js/", import.meta.url);
    const sourceOf = (file: string) =>
      readFileSync(new URL(file, vendor), "utf8");
    for (const file of ["paginator.js", "fixed-layout.js"]) {
      const source = sourceOf(file);
      const sandboxes = [
        ...source.matchAll(/setAttribute\('sandbox', '([^']*)'\)/g),
      ].map((m) => m[1]);
      expect(sandboxes, file).toEqual(["allow-same-origin"]);
      const policies = [
        ...source.matchAll(/setAttribute\('csp', "([^"]*)"\)/g),
      ].map((m) => m[1]);
      expect(policies, file).toEqual([FRAME_POLICY]);
    }
    // No vendored file ever lets a frame run scripts, and a link out of a book never
    // reaches the reader's own window.open.
    for (const file of readdirSync(vendor).filter((f) => f.endsWith(".js"))) {
      for (const [, value] of sourceOf(file).matchAll(
        /setAttribute\('sandbox', '([^']*)'\)/g,
      )) {
        expect(value, file).not.toContain("allow-scripts");
      }
      expect(sourceOf(file), file).not.toMatch(/\b(globalThis|window)\.open\(/);
    }
    expect(FRAME_POLICY).toBe("script-src 'none'; object-src 'none'");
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

  test("the policy goes in the real head, whatever comes before it", () => {
    // A processing instruction that names <head>, as XMLSerializer writes it unescaped.
    const instruction = `<?xml version="1.0"?>\n<?xml-stylesheet href="s.css" title="<head>"?>\n<html xmlns="http://www.w3.org/1999/xhtml"><head><title>T</title></head><body/></html>`;
    const realHead = (text: string) =>
      text.indexOf("<head><title>") + "<head>".length;
    expect(withNoScripts(instruction).indexOf(NO_SCRIPTS_META)).toBe(
      realHead(instruction),
    );
    // A doctype whose public id says <head>.
    const doctype = `<!DOCTYPE html PUBLIC "<head>" "about:legacy-compat"><html><head><title>T</title></head></html>`;
    expect(withNoScripts(doctype).indexOf(NO_SCRIPTS_META)).toBe(
      realHead(doctype),
    );
  });

  test("a page's hints to reach a server early are taken out", () => {
    const hinted = `<html><head><link rel="preconnect" href="https://t.example"/><link rel="DNS-Prefetch" href="//t.example"><link href="s.css" rel="stylesheet"/><link rel="prefetch prerender" href="https://t.example/next"/><link rel='preload' as='font' href='https://t.example/f.woff2'/><link rel="modulepreload" href="https://t.example/m.js"></head><body/></html>`;
    const secured = withNoScripts(hinted);
    expect(secured).not.toContain("t.example");
    expect(secured).toContain('<link href="s.css" rel="stylesheet"/>');
  });

  test("a page's frame keeps the reader's keys and opens no menu of its own", () => {
    const doc = new EventTarget();
    const keys: string[] = [];
    guardSection(doc, (e) => keys.push(e.type));
    // WebView2's own menu would offer "Open link in new window".
    const menu = new Event("contextmenu", { cancelable: true });
    doc.dispatchEvent(menu);
    expect(menu.defaultPrevented).toBe(true);
    doc.dispatchEvent(new Event("keydown"));
    expect(keys).toEqual(["keydown"]);
  });

  test("a part named in another case than the book's own is found", async () => {
    const chapter = `http://files-content.localhost/${TOKEN}/OEBPS/chapter%201.xhtml`;
    const { asked, fetcher } = fakeFetch({ [chapter]: "<html/>" });
    const loader = makeLoader(epubToken(), fetcher);
    // The manifest says one case, the zip another: Rust serves the zip's name.
    expect(await loader.loadText("oebps/Chapter 1.XHTML")).toBe("<html/>");
    expect(asked).toEqual([chapter]);
    expect(loader.getSize("oebps/FONTS/serif.WOFF2")).toBe(30000);
  });

  test("a comic's pages are found whatever their extension's case", () => {
    const book = makeComicBook(
      {
        entries: ["P1.JPG", "p2.png", "P3.Webp", "notes.TXT"].map(
          (filename) => ({ filename }),
        ),
        loadBlob: async () => new Blob(),
        getSize: () => 1,
      },
      { name: "comic.cbz" },
    );
    expect(book.sections.map((s) => s.id)).toEqual([
      "P1.JPG",
      "p2.png",
      "P3.Webp",
    ]);
  });

  test("a MOBI or AZW3 with DRM is known before it's opened", async () => {
    const serve = (bytes: Uint8Array) =>
      (async (_input: RequestInfo | URL, init?: RequestInit) => {
        const range = new Headers(init?.headers).get("Range") ?? "";
        const [, from = "0", to = "0"] = /bytes=(\d+)-(\d+)/.exec(range) ?? [];
        return new Response(bytes.slice(Number(from), Number(to) + 1), {
          status: 206,
        });
      }) as typeof fetch;
    const html = "<html><body><p>One</p></body></html>";
    for (const [encryption, isProtected] of [
      [0, false],
      [1, true],
      [2, true],
    ] as const) {
      const bytes = makeMobi(html, 16, encryption);
      const file = rangeFile("u", bytes.length, "b.azw3", serve(bytes));
      expect(await isProtectedMobi(file), String(encryption)).toBe(isProtected);
    }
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
