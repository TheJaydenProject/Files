import { expect, test } from "bun:test";
import { createHash } from "node:crypto";
import createDOMPurify from "dompurify";
import { JSDOM } from "jsdom";
import {
  imageSources,
  PREVIEW_STYLE,
  previewPage,
  renderMarkdown,
  sanitizerFor,
} from "./markdown";

const purify = createDOMPurify(
  new JSDOM("").window as unknown as Parameters<typeof createDOMPurify>[0],
);
const sanitize = sanitizerFor(purify);

test("scripts_are_stripped", () => {
  const html = renderMarkdown(
    [
      "# Hello",
      "",
      "<script>alert(1)</script>",
      "",
      '<img src="x.png" onerror="alert(2)">',
      "",
      '<a href="#" onclick="alert(3)">click</a> [bad](javascript:alert(4))',
    ].join("\n"),
    "C:\\docs",
    new Map(),
    sanitize,
  );
  expect(html).toContain("<h1");
  expect(html).toContain("Hello");
  expect(html).not.toContain("<script");
  expect(html).not.toContain("onerror");
  expect(html).not.toContain("onclick");
  // A javascript: link is no link at all (its text may stay, as text).
  expect(html).not.toMatch(/href\s*=\s*"?javascript:/i);
});

test("relative_images_use_content_tokens", () => {
  const urls = new Map([
    ["c:\\docs\\img\\a.png", "http://files-file.localhost/tok123"],
  ]);
  const html = renderMarkdown(
    [
      "![a picture](img/a.png)",
      "",
      "![remote](https://example.com/x.png)",
      "",
      "![missing](nope.png)",
    ].join("\n"),
    "C:\\docs",
    urls,
    sanitize,
  );
  expect(html).toContain('src="http://files-file.localhost/tok123"');
  expect(html).toContain('alt="a picture"');
  // Nothing is fetched from the web, nor from the app's own origin.
  expect(html).not.toContain("example.com");
  expect(html).not.toContain("nope.png");
});

test("srcset, poster and media sources from the web are stripped", () => {
  const html = renderMarkdown(
    [
      '<img src="x.png" srcset="https://example.com/a.png 2x">',
      "",
      '<video poster="https://example.com/p.png" src="https://example.com/v.mp4"></video>',
      "",
      '<picture><source srcset="https://example.com/b.png"><img src="y.png"></picture>',
    ].join("\n"),
    "C:\\docs",
    new Map(),
    sanitize,
  );
  expect(html).not.toContain("example.com");
});

test("the preview's stylesheet is one the app's CSP allows", async () => {
  const page = previewPage("<p>hi</p>", true);
  expect(page).toContain(`<style>${PREVIEW_STYLE}</style>`);
  expect(page).toContain('<html class="dark">');
  expect(previewPage("<p>hi</p>", false)).toContain('<html class="light">');
  // The frame takes the app's CSP too (a srcdoc document inherits it). Release
  // style-src allows inline styles, which the books reader's pages need, and a hash or
  // nonce beside 'unsafe-inline' turns it off in WebView2: the stylesheet's hash
  // belongs there only once 'unsafe-inline' goes.
  const hash = createHash("sha256")
    .update(PREVIEW_STYLE, "utf8")
    .digest("base64");
  const conf = await Bun.file(
    new URL("../../../src-tauri/tauri.conf.json", import.meta.url),
  ).json();
  const styleSrc: string[] =
    (conf.app.security.csp as string)
      .split(";")
      .map((directive) => directive.trim().split(/\s+/))
      .find(([name]) => name === "style-src")
      ?.slice(1) ?? [];
  const hashesAndNonces = styleSrc.filter(
    (source) => source.startsWith("'sha256-") || source.startsWith("'nonce-"),
  );
  if (styleSrc.includes("'unsafe-inline'")) {
    expect(hashesAndNonces).toEqual([]);
  } else {
    expect(styleSrc).toContain(`'sha256-${hash}'`);
  }
});

test("a Markdown file's relative pictures are found, .. and %20 included", () => {
  expect(
    imageSources(
      "![a](img/a.png) ![b](../b%20c.jpg) ![w](https://x.org/y.png) ![d](data:image/png;base64,AA==)",
      "C:\\docs\\sub",
    ),
  ).toEqual(["C:\\docs\\sub\\img\\a.png", "C:\\docs\\b c.jpg"]);
});
