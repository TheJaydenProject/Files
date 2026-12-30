import DOMPurify from "dompurify";
import { useEffect, useState } from "react";
import { commands } from "../../bindings";
import { imageSources, renderMarkdown, sanitizerFor } from "./markdown";

const sanitize = sanitizerFor(DOMPurify);

/** The page around the preview's HTML: no scripts at all, pictures only from tokens. */
function pageOf(html: string, isDark: boolean): string {
  const fg = isDark ? "#e8e8e8" : "#1b1b1b";
  const bg = isDark ? "#262626" : "#ffffff";
  const muted = isDark ? "#a0a0a0" : "#5f5f5f";
  const border = isDark ? "#3c3c3c" : "#d4d4d4";
  const code = isDark ? "#2f2f2f" : "#f0f0f0";
  const link = isDark ? "#4cc2ff" : "#005fb8";
  return `<!DOCTYPE html><html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src http://files-file.localhost data:; style-src 'unsafe-inline'">
<style>
body { margin: 0 auto; padding: 16px 24px; max-width: 80ch; background: ${bg}; color: ${fg};
  font: 15px/1.6 "Segoe UI Variable Text", "Segoe UI", sans-serif; }
h1, h2 { border-bottom: 1px solid ${border}; padding-bottom: 4px; }
a { color: ${link}; }
code, pre { font-family: "Cascadia Mono", Consolas, monospace; background: ${code}; border-radius: 4px; }
code { padding: 1px 4px; }
pre { padding: 8px 12px; overflow: auto; }
pre code { padding: 0; background: none; }
blockquote { margin: 0; padding-left: 12px; border-left: 3px solid ${border}; color: ${muted}; }
table { border-collapse: collapse; }
th, td { border: 1px solid ${border}; padding: 4px 10px; }
img { max-width: 100%; }
</style></head><body>${html}</body></html>`;
}

function readIsDark(): boolean {
  return document.documentElement.dataset.theme !== "light";
}

/** Whether the window shows its dark theme now, following a change of theme. */
function useIsDark(): boolean {
  const [isDark, setIsDark] = useState(readIsDark);
  useEffect(() => {
    const observer = new MutationObserver(() => setIsDark(readIsDark()));
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-theme"],
    });
    return () => observer.disconnect();
  }, []);
  return isDark;
}

/**
 * The Markdown preview (Ctrl+Shift+V, Ctrl+K V beside the text): markdown-it's HTML,
 * cleaned by DOMPurify, in a frame that runs no script; pictures beside the file show
 * through files-file tokens.
 */
export function MarkdownPreview(props: { text: string; baseDir: string }) {
  const { text, baseDir } = props;
  const isDark = useIsDark();
  const [urls, setUrls] = useState<ReadonlyMap<string, string>>(new Map());
  const wanted = imageSources(text, baseDir)
    .map((p) => p.toLowerCase())
    .filter((p) => !urls.has(p));
  const missing = [...new Set(wanted)].join("\n");

  useEffect(() => {
    if (missing === "") return;
    const paths = missing.split("\n");
    let isCurrent = true;
    void commands.editorPreviewUrls({ paths }).then((found) => {
      if (!isCurrent) return;
      setUrls((all) => {
        const next = new Map(all);
        paths.forEach((path, i) => {
          const url = found[i];
          // A picture that isn't there stays missing, and isn't asked for again.
          next.set(path, url ?? "");
        });
        return next;
      });
    });
    return () => {
      isCurrent = false;
    };
  }, [missing]);

  const html = renderMarkdown(text, baseDir, urls, sanitize);
  return (
    <iframe
      className="editor-preview"
      sandbox=""
      srcDoc={pageOf(html, isDark)}
      title="Markdown preview"
    />
  );
}
