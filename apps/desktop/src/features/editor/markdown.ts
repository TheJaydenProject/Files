// The editor's Markdown preview (Ctrl+Shift+V, Part II "Text editor window"):
// markdown-it's HTML, cleaned by DOMPurify, drawn in a sandboxed frame. Its pictures
// come only from the files beside the document, through files-file tokens: nothing is
// fetched from the web or from the app's own origin.

import type { DOMPurify } from "dompurify";
import MarkdownIt from "markdown-it";

/** The pictures a page may show: files-file tokens and data: pictures. */
const ALLOWED_URI =
  /^(?:#|https?:|mailto:|http:\/\/files-file\.localhost\/|data:image\/)/i;

/**
 * The cleaner for the preview's HTML: no scripts, handlers, styles, forms or frames;
 * a link keeps its address only as a title (the frame can't follow it), and a picture
 * (or any media) only a files-file or data: source: no srcset or poster, which would
 * name the web's.
 */
export function sanitizerFor(purify: DOMPurify): (html: string) => string {
  purify.addHook("afterSanitizeAttributes", (node) => {
    if (node.tagName === "A") {
      const href = node.getAttribute("href") ?? "";
      if (!href.startsWith("#")) {
        node.removeAttribute("href");
        if (href !== "") node.setAttribute("title", href);
      }
    }
    if (node.hasAttribute("src")) {
      const src = node.getAttribute("src") ?? "";
      if (!/^(?:http:\/\/files-file\.localhost\/|data:image\/)/i.test(src)) {
        node.removeAttribute("src");
      }
    }
  });
  return (html) =>
    purify.sanitize(html, {
      USE_PROFILES: { html: true },
      FORBID_TAGS: ["style", "form", "input", "button", "textarea", "select"],
      FORBID_ATTR: ["style", "srcset", "poster"],
      ALLOWED_URI_REGEXP: ALLOWED_URI,
    });
}

/**
 * The preview page's stylesheet: one fixed text, as the app's CSP (which the frame
 * inherits) allows it by its hash; the page's class picks the theme. A change here
 * changes the hash: tauri.conf.json's style-src must follow (markdown.test.ts checks).
 */
export const PREVIEW_STYLE = [
  ":root { --fg: #1b1b1b; --bg: #ffffff; --muted: #5f5f5f; --border: #d4d4d4; --code: #f0f0f0; --link: #005fb8; }",
  ":root.dark { --fg: #e8e8e8; --bg: #262626; --muted: #a0a0a0; --border: #3c3c3c; --code: #2f2f2f; --link: #4cc2ff; }",
  'body { margin: 0 auto; padding: 16px 24px; max-width: 80ch; background: var(--bg); color: var(--fg); font: 15px/1.6 "Segoe UI Variable Text", "Segoe UI", sans-serif; }',
  "h1, h2 { border-bottom: 1px solid var(--border); padding-bottom: 4px; }",
  "a { color: var(--link); }",
  'code, pre { font-family: "Cascadia Mono", Consolas, monospace; background: var(--code); border-radius: 4px; }',
  "code { padding: 1px 4px; }",
  "pre { padding: 8px 12px; overflow: auto; }",
  "pre code { padding: 0; background: none; }",
  "blockquote { margin: 0; padding-left: 12px; border-left: 3px solid var(--border); color: var(--muted); }",
  "table { border-collapse: collapse; }",
  "th, td { border: 1px solid var(--border); padding: 4px 10px; }",
  "img { max-width: 100%; }",
].join("\n");

/** The page around the preview's HTML: no scripts at all, pictures only from tokens. */
export function previewPage(html: string, isDark: boolean): string {
  return `<!DOCTYPE html><html class="${isDark ? "dark" : "light"}"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src http://files-file.localhost data:; style-src 'unsafe-inline'">
<style>${PREVIEW_STYLE}</style></head><body>${html}</body></html>`;
}

/** Whether a link or picture address names a place of its own (a scheme, a full path). */
function isAbsolute(src: string): boolean {
  return (
    /^[a-z][a-z0-9+.-]*:/i.test(src) ||
    src.startsWith("/") ||
    src.startsWith("\\")
  );
}

/** `rel` (written with / or \, %-escapes allowed) from `baseDir`, with . and .. resolved. */
function resolve(baseDir: string, rel: string): string {
  let decoded = rel;
  try {
    decoded = decodeURI(rel);
  } catch {
    // A stray % stays as written.
  }
  const parts = baseDir.split("\\").filter((p) => p !== "");
  for (const part of decoded.split(/[\\/]/)) {
    if (part === "" || part === ".") continue;
    if (part === "..") {
      if (parts.length > 1) parts.pop();
      continue;
    }
    parts.push(part);
  }
  const joined = parts.join("\\");
  return baseDir.startsWith("\\\\") ? `\\\\${joined}` : joined;
}

const markdown = new MarkdownIt({ html: true, linkify: true });

/** The full paths of the pictures a Markdown text shows from beside it. */
export function imageSources(text: string, baseDir: string): string[] {
  const found: string[] = [];
  const walk = (tokens: ReturnType<typeof markdown.parse>) => {
    for (const token of tokens) {
      if (token.type === "image") {
        const src = String(token.attrGet("src") ?? "");
        if (src !== "" && !isAbsolute(src)) found.push(resolve(baseDir, src));
      }
      if (token.children !== null) walk(token.children);
    }
  };
  walk(markdown.parse(text, {}));
  return found;
}

/**
 * `text` as clean HTML: a picture beside the document shows through its files-file
 * token in `urls` (by lowercased full path), any other picture loses its source.
 */
export function renderMarkdown(
  text: string,
  baseDir: string,
  urls: ReadonlyMap<string, string>,
  sanitize: (html: string) => string,
): string {
  const tokens = markdown.parse(text, {});
  const rewrite = (list: typeof tokens) => {
    for (const token of list) {
      if (token.type === "image") {
        const src = String(token.attrGet("src") ?? "");
        // A data: picture is in the text itself; anything else absolute is the web's.
        const url = /^data:image\//i.test(src)
          ? src
          : src === "" || isAbsolute(src)
            ? undefined
            : urls.get(resolve(baseDir, src).toLowerCase());
        token.attrSet("src", url ?? "");
      }
      if (token.children !== null) rewrite(token.children);
    }
  };
  rewrite(tokens);
  return sanitize(markdown.renderer.render(tokens, markdown.options, {}));
}
