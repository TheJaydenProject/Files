import {
  type KeyboardEvent,
  type PointerEvent,
  type SyntheticEvent,
  useEffect,
  useRef,
  useState,
} from "react";
import { type CloudBadge, commands } from "../../bindings";
import { activePane } from "../panes/active-pane";
import { HandlerPreview, takePanel } from "./handler-preview";
import { MediaPreview } from "./media-preview";
import {
  asksBeforeReading,
  decodeText,
  nextShown,
  onlineOnlyNote,
  previewKind,
  TEXT_LIMIT,
  textNote,
  whyPictureFailed,
} from "./preview-model";
import "./preview.css";

/** The panel's width until it is dragged, and again after a double-click. */
export const PREVIEW_WIDTH = 320;
const MIN_WIDTH = 160;
/** How far Left and Right move the edge. */
const KEY_STEP = 16;
/** How long the cursor rests on a row before it previews: holding Down reads nothing. */
const SETTLE_MS = 120;

/** The row under the cursor, as the panel needs it. */
export interface PreviewTarget {
  path: string;
  name: string;
  size: number;
  isDir: boolean;
  /** Changes when the file does, so a changed file is read again. */
  modifiedMs: number;
  /** Its cloud state: an online-only file is read only when asked (13A fix X4). */
  cloud?: CloudBadge | null;
}

type Shown =
  | { kind: "message"; text: string }
  /** An online-only file: reading it downloads it, so the person asks (X4). */
  | { kind: "online"; text: string }
  | { kind: "text"; text: string; note: string | null }
  | { kind: "picture"; url: string; isPdf: boolean }
  | {
      kind: "media";
      media: "video" | "audio";
      url: string;
      name: string;
      /** The file and the "Show again" count it was read for: a growing file keeps
       * playing (X24). */
      path: string;
      reload: number;
    }
  /** A kind Files can't read, offered to Windows' preview handler for it (B-26). */
  | { kind: "handler"; path: string; fallback: string };

/**
 * Opens a file for the panel and reads what it shows: a picture's URL (a PDF's is its
 * first page, drawn by Windows), or text.
 */
async function load(
  path: string,
  name: string,
  kind: "text" | "picture" | "pdf" | "video" | "audio",
  reload: number,
): Promise<Shown> {
  const opened =
    kind === "pdf"
      ? await commands.previewPdf({ path })
      : await commands.previewOpen({ path });
  if (opened.status === "error") {
    return { kind: "message", text: opened.error.message };
  }
  const { url, size } = opened.data;
  if (kind === "video" || kind === "audio") {
    return { kind: "media", media: kind, url, name, path, reload };
  }
  if (kind !== "text") return { kind: "picture", url, isPdf: kind === "pdf" };
  try {
    const answer = await fetch(url, {
      headers: { Range: `bytes=0-${TEXT_LIMIT - 1}` },
    });
    const text = decodeText(new Uint8Array(await answer.arrayBuffer()));
    if (text === null) {
      return { kind: "message", text: "This file doesn't look like text." };
    }
    return { kind: "text", text, note: textNote(size) };
  } catch {
    return { kind: "message", text: "The file couldn't be read." };
  }
}

/**
 * The preview beside a pane (DESIGN Part II): the file under the cursor as text (its
 * first 1 MB) or as a picture; other kinds say why not. The edge drags to resize, and
 * a double-click puts it back. `zoom` null fits a picture; text scales with it.
 */
export function PreviewPanel({
  target,
  width,
  zoom,
  reload,
  onFitted,
  onWidth,
}: {
  target: PreviewTarget | null;
  width: number;
  zoom: number | null;
  /** Rises on "Show the previewed file again". */
  reload: number;
  /** Told the fraction of its own size a fitted picture shows at. */
  onFitted(fraction: number): void;
  onWidth(width: number): void;
}) {
  const [shown, setShown] = useState<Shown>({
    kind: "message",
    text: "Nothing to preview.",
  });
  // The picture's own width, once it has loaded: a zoom is a fraction of it.
  const [natural, setNatural] = useState(0);
  // This panel's own handler window, whichever file it shows (13A fix X7).
  const [hostPanel] = useState(takePanel);
  const bodyRef = useRef<HTMLDivElement>(null);
  const drag = useRef<{ x: number; width: number; most: number } | null>(null);

  const path = target?.path ?? null;
  const name = target?.name ?? "";
  const size = target?.size ?? 0;
  const isDir = target?.isDir ?? false;
  const modifiedMs = target?.modifiedMs ?? 0;
  const cloud = target?.cloud ?? null;
  // The online-only file the person asked to preview, which may download it (X4).
  const [askedPath, setAskedPath] = useState<string | null>(null);
  useEffect(() => {
    // `reload` and `modifiedMs` only say when to read the file again.
    void reload;
    void modifiedMs;
    setNatural(0);
    if (path === null) {
      setShown({ kind: "message", text: "Nothing to preview." });
      return;
    }
    if (isDir) {
      setShown({ kind: "message", text: "Folders have no preview." });
      return;
    }
    // Reading an online-only file downloads it: nothing is read until asked (13A fix X4).
    if (asksBeforeReading({ cloud, isDir }) && askedPath !== path) {
      setShown({ kind: "online", text: onlineOnlyNote(size) });
      return;
    }
    const kind = previewKind(name, size);
    if (typeof kind === "object") {
      // Offered to Windows' handler once the cursor rests, as reading a file waits; it
      // says the kind's words itself when there's none, or handlers are off.
      setShown({ kind: "message", text: "" });
      const offered = setTimeout(() => {
        setShown({ kind: "handler", path, fallback: kind.unsupported });
      }, SETTLE_MS);
      return () => clearTimeout(offered);
    }
    let isCurrent = true;
    const timer = setTimeout(() => {
      void load(path, name, kind, reload).then((next) => {
        if (isCurrent) setShown((prev) => nextShown(prev, next));
      });
    }, SETTLE_MS);
    return () => {
      isCurrent = false;
      clearTimeout(timer);
    };
  }, [path, name, size, isDir, modifiedMs, reload, cloud, askedPath]);

  /** Its own width, and the fraction of it the picture shows at while it fits. */
  const onPictureLoad = (e: SyntheticEvent<HTMLImageElement>) => {
    const image = e.currentTarget;
    const body = bodyRef.current;
    setNatural(image.naturalWidth);
    if (body === null || image.naturalWidth === 0) return;
    onFitted(
      Math.min(
        1,
        body.clientWidth / image.naturalWidth,
        body.clientHeight / image.naturalHeight,
      ),
    );
  };

  /** The widest the panel may be: most of the pane, measured as the edge moves. */
  const mostOf = (edge: HTMLElement) =>
    Math.max(PREVIEW_WIDTH, (edge.closest(".pane")?.clientWidth ?? 900) * 0.7);
  const clamp = (next: number, most: number) =>
    Math.round(Math.min(Math.max(next, MIN_WIDTH), most));
  const onEdgeDown = (e: PointerEvent<HTMLDivElement>) => {
    e.currentTarget.setPointerCapture(e.pointerId);
    drag.current = { x: e.clientX, width, most: mostOf(e.currentTarget) };
  };
  const onEdgeMove = (e: PointerEvent<HTMLDivElement>) => {
    const from = drag.current;
    if (from === null) return;
    // The edge is on the panel's left: dragging it left widens the panel.
    onWidth(clamp(from.width + from.x - e.clientX, from.most));
  };
  const onEdgeKey = (e: KeyboardEvent<HTMLDivElement>) => {
    const most = mostOf(e.currentTarget);
    if (e.key === "ArrowLeft") onWidth(clamp(width + KEY_STEP, most));
    else if (e.key === "ArrowRight") onWidth(clamp(width - KEY_STEP, most));
    else return;
    e.preventDefault();
    e.stopPropagation();
  };

  const scale = zoom ?? 1;
  return (
    <aside className="preview" style={{ width }} aria-label="Preview">
      {/* biome-ignore lint/a11y/useSemanticElements: an <hr> can't be dragged or take keys; this is the WAI-ARIA window splitter. */}
      <div
        className="preview-edge"
        role="separator"
        aria-orientation="vertical"
        aria-label="Preview width"
        aria-valuenow={width}
        aria-valuemin={MIN_WIDTH}
        tabIndex={0}
        onPointerDown={onEdgeDown}
        onPointerMove={onEdgeMove}
        onPointerUp={() => {
          drag.current = null;
        }}
        onDoubleClick={() => onWidth(PREVIEW_WIDTH)}
        onKeyDown={onEdgeKey}
      />
      <div className="preview-main">
        <p className="preview-name" title={target?.path}>
          {target?.name ?? ""}
        </p>
        <div ref={bodyRef} className="preview-body">
          {shown.kind === "message" && (
            <p className="preview-message" role="status">
              {shown.text}
            </p>
          )}
          {shown.kind === "text" && (
            <>
              {shown.note !== null && (
                <p className="preview-note" role="status">
                  {shown.note}
                </p>
              )}
              <pre
                className="preview-text"
                style={{ fontSize: `${12 * scale}px` }}
              >
                {shown.text}
              </pre>
            </>
          )}
          {shown.kind === "online" && (
            <div className="preview-message">
              <p role="status">{shown.text}</p>
              <button
                type="button"
                className="button"
                onClick={() => setAskedPath(path)}
              >
                Preview it
              </button>
            </div>
          )}
          {shown.kind === "handler" && (
            <HandlerPreview
              key={shown.path}
              path={shown.path}
              panel={hostPanel}
              fallback={shown.fallback}
            />
          )}
          {shown.kind === "media" && (
            <MediaPreview
              key={shown.url}
              kind={shown.media}
              name={shown.name}
              url={shown.url}
              onOpenInApp={() => activePane()?.open()}
            />
          )}
          {shown.kind === "picture" && (
            <img
              className="preview-picture"
              data-fit={zoom === null || natural === 0}
              src={shown.url}
              alt={target?.name ?? ""}
              onLoad={onPictureLoad}
              onError={() => {
                // A picture element can't read why: ask once more, for Rust's reason.
                const { url, isPdf } = shown;
                void whyPictureFailed(url, isPdf ? "pdf" : "picture").then(
                  (text) =>
                    setShown((now) =>
                      now.kind === "picture" && now.url === url
                        ? { kind: "message", text }
                        : now,
                    ),
                );
              }}
              style={
                zoom === null || natural === 0
                  ? undefined
                  : { width: `${natural * zoom}px`, maxWidth: "none" }
              }
            />
          )}
        </div>
      </div>
    </aside>
  );
}
