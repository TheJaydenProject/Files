import { expect, test } from "bun:test";
import createDOMPurify from "dompurify";
import { JSDOM } from "jsdom";
import { imageSources, renderMarkdown, sanitizerFor } from "./markdown";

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

test("a Markdown file's relative pictures are found, .. and %20 included", () => {
  expect(
    imageSources(
      "![a](img/a.png) ![b](../b%20c.jpg) ![w](https://x.org/y.png) ![d](data:image/png;base64,AA==)",
      "C:\\docs\\sub",
    ),
  ).toEqual(["C:\\docs\\sub\\img\\a.png", "C:\\docs\\b c.jpg"]);
});
