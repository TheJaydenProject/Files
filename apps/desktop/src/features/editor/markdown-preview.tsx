import DOMPurify from "dompurify";
import { useEffect, useState } from "react";
import { commands } from "../../bindings";
import {
  imageSources,
  previewPage,
  renderMarkdown,
  sanitizerFor,
} from "./markdown";

const sanitize = sanitizerFor(DOMPurify);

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
      srcDoc={previewPage(html, isDark)}
      title="Markdown preview"
    />
  );
}
