import "pdfjs-dist/web/pdf_viewer.css";
import type { PDFDocumentProxy } from "pdfjs-dist";
import type { EventBus, PDFViewer } from "pdfjs-dist/web/pdf_viewer.mjs";
import { type CSSProperties, useEffect, useRef, useState } from "react";
import { commands, type SettingsDto_Serialize } from "../../bindings";
import { createDispatcher, fieldKeepsKey } from "../../commands/dispatcher";
import { buildKeymap } from "../../commands/keymap";
import { getCommand, listCommands, titleOf } from "../../commands/registry";
import { Titlebar } from "../frame/titlebar";
import { startJob } from "../ops/jobs";
import { setActivePdf } from "./active-pdf";
import { type PdfControls, pdfToolbar } from "./pdf-commands";
import {
  type Columns,
  columnsOf,
  fitZoom,
  type MoveKey,
  nextTarget,
  PAGE_GAP,
  sizesAtFullScale,
} from "./pdf-grid";
import { loadViewerLib, pdfAssets, pdfjs } from "./pdf-lib";
import { fetchSource, openPdf, whyNotOpened } from "./pdf-load";
import { PdfStrip } from "./pdf-strip";
import "../viewer/viewer.css";
import "./pdf.css";

const CTX = { area: "pdf" as const };

/** What the prompt under the toolbar asks. */
type Prompt = { kind: "rename"; text: string } | { kind: "delete" };

/** pdf.js's viewer and the event bus it talks on, once the document is shown. */
interface Shown {
  viewer: PDFViewer;
  eventBus: EventBus;
  scrollModes: { vertical: number; wrapped: number };
}

/** Segoe Fluent Icons for the toolbar's buttons that have one. */
const GLYPHS: Record<string, string> = {
  "pdf.previous": "\uE76B",
  "pdf.next": "\uE76C",
  "pdf.zoom-in": "\uE8A3",
  "pdf.zoom-out": "\uE71F",
  "pdf.fit": "\uE9A6",
  "pdf.full-screen": "\uE740",
  "pdf.strip": "\uE8A9",
  "pdf.mark": "\uE734",
  "pdf.rename": "\uE8AC",
  "pdf.delete": "\uE74D",
  "pdf.copy-path": "\uE8C8",
  "pdf.copy": "\uE8C8",
  "pdf.link": "\uE71B",
};

/** How many recently visited pages show as chips. */
const CHIPS = 6;

function runCommand(id: string): void {
  const command = getCommand(id);
  if (command === undefined) return;
  (async () => command.run(CTX))().catch((e: unknown) => {
    console.error(`Command ${id} failed:`, e);
  });
}

function folderOf(path: string): string {
  const at = path.lastIndexOf("\\");
  return at <= 2 ? path.slice(0, at + 1) : path.slice(0, at);
}

function joinPath(folder: string, name: string): string {
  return folder.endsWith("\\") ? `${folder}${name}` : `${folder}\\${name}`;
}

/** The selected text inside the reader, if any. */
function selectedText(): string {
  return window.getSelection()?.toString() ?? "";
}

/**
 * The PDF reader (DESIGN FR-12, Part II "PDF"): pages from pdf.js, read from Rust in
 * parts, laid out 1 to 5 to a row, the cover alone when asked, the zoom fitted or set.
 */
export function PdfWindow() {
  const [settings, setSettings] = useState<SettingsDto_Serialize | null>(null);
  /** The file the window opened; a rename changes `path`, not the open document. */
  const [opened, setOpened] = useState<string | null>(null);
  const [path, setPath] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [readOnly, setReadOnly] = useState(false);
  const [doc, setDoc] = useState<PDFDocumentProxy | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [page, setPage] = useState(1);
  const [pageText, setPageText] = useState("1");
  const [columns, setColumns] = useState<Columns>(1);
  const [cover, setCover] = useState(false);
  const [zoom, setZoom] = useState<number | "fit">("fit");
  const [scale, setScale] = useState(1);
  const [keepsZoom, setKeepsZoom] = useState(false);
  const [isFullScreen, setIsFullScreen] = useState(false);
  const [isStripShown, setIsStripShown] = useState(false);
  const [isMarked, setIsMarked] = useState(false);
  const [isLinked, setIsLinked] = useState(false);
  const [chips, setChips] = useState<readonly number[]>([]);
  const [prompt, setPrompt] = useState<Prompt | null>(null);
  /** Bumped when the layout must be worked out again: pages ready, window resized. */
  const [layoutVersion, setLayoutVersion] = useState(0);
  const stageRef = useRef<HTMLDivElement>(null);
  const pagesRef = useRef<HTMLDivElement>(null);
  const shownRef = useRef<Shown | null>(null);
  const urlRef = useRef("");

  // What this window shows, and the settings the reader starts from.
  useEffect(() => {
    void commands.settingsGet().then((result) => {
      if (result.status !== "ok") return;
      const viewer = result.data.config.viewer;
      setSettings(result.data);
      setColumns(columnsOf(viewer.pdf_columns));
      setCover(viewer.pdf_cover);
      setKeepsZoom(viewer.keep_zoom);
    });
    void commands.readerFirst().then((result) => {
      if (result.status === "ok") {
        setOpened(result.data.path);
        setPath(result.data.path);
        setName(result.data.name);
      } else {
        setProblem(result.error.message);
      }
    });
  }, []);

  // The document: a token for this window, then pdf.js reading it in parts.
  useEffect(() => {
    if (opened === null) return;
    let isCurrent = true;
    let opening: ReturnType<typeof openPdf> | null = null;
    void commands.pdfOpen({ path: opened }).then((result) => {
      if (!isCurrent) return;
      if (result.status === "error") {
        setProblem(result.error.message);
        return;
      }
      urlRef.current = result.data.url;
      setReadOnly(result.data.readOnly);
      opening = openPdf(
        pdfjs,
        fetchSource(() => urlRef.current, result.data.size),
        { assets: pdfAssets },
      );
      opening.done.then(
        (loaded) => {
          if (isCurrent) setDoc(loaded);
        },
        (e: unknown) => {
          if (isCurrent) setProblem(whyNotOpened(e));
        },
      );
    });
    return () => {
      isCurrent = false;
      void opening?.task.destroy();
    };
  }, [opened]);

  // pdf.js's viewer over the stage, for as long as the document is open.
  useEffect(() => {
    const stage = stageRef.current;
    const pages = pagesRef.current;
    if (doc === null || stage === null || pages === null) return;
    let isCurrent = true;
    void loadViewerLib().then((lib) => {
      if (!isCurrent) return;
      const eventBus = new lib.EventBus();
      const linkService = new lib.PDFLinkService({ eventBus });
      const viewer = new lib.PDFViewer({
        container: stage,
        viewer: pages,
        eventBus,
        linkService,
        removePageBorders: true,
        annotationEditorMode: pdfjs.AnnotationEditorType.NONE,
        enableAutoLinking: true,
      });
      linkService.setViewer(viewer);
      eventBus.on("pagechanging", (e: { pageNumber: number }) => {
        setPage(e.pageNumber);
        setPageText(String(e.pageNumber));
      });
      eventBus.on("scalechanging", (e: { scale: number }) => setScale(e.scale));
      eventBus.on("pagesinit", () => {
        if (!isCurrent) return;
        shownRef.current = {
          viewer,
          eventBus,
          scrollModes: {
            vertical: lib.ScrollMode.VERTICAL,
            wrapped: lib.ScrollMode.WRAPPED,
          },
        };
        setLayoutVersion((v) => v + 1);
        stage.focus();
      });
      viewer.setDocument(doc);
      linkService.setDocument(doc);
    });
    return () => {
      isCurrent = false;
      shownRef.current?.viewer.cleanup();
      shownRef.current = null;
    };
  }, [doc]);

  // The layout: columns, the cover alone, and the zoom, fitted to the stage when "fit".
  useEffect(() => {
    void layoutVersion;
    const shown = shownRef.current;
    const stage = stageRef.current;
    if (shown === null || stage === null) return;
    const { viewer, scrollModes } = shown;
    const wanted = columns === 1 ? scrollModes.vertical : scrollModes.wrapped;
    if (viewer.scrollMode !== wanted) viewer.scrollMode = wanted;
    if (zoom !== "fit") {
      viewer.currentScale = zoom;
      return;
    }
    // pdf.js starts with no scale, and its page views have no size until it has one.
    if (!(viewer.currentScale > 0)) viewer.currentScale = 1;
    const views = Array.from({ length: viewer.pagesCount }, (_, i) => {
      const view = viewer.getPageView(i) as {
        viewport: { width: number; height: number };
      };
      return view.viewport;
    });
    const sizes = sizesAtFullScale(views, viewer.currentScale);
    if (sizes === null) return;
    const room = {
      width: stage.clientWidth - 2 * PAGE_GAP,
      height: stage.clientHeight - 2 * PAGE_GAP,
    };
    const fitted = fitZoom(sizes, columns, cover, room);
    if (fitted > 0) viewer.currentScale = fitted;
  }, [columns, cover, zoom, layoutVersion]);

  // A fitted zoom follows the window's size, unless the zoom is kept (K).
  useEffect(() => {
    const stage = stageRef.current;
    if (stage === null || zoom !== "fit" || keepsZoom) return;
    const observer = new ResizeObserver(() => setLayoutVersion((v) => v + 1));
    observer.observe(stage);
    return () => observer.disconnect();
  }, [zoom, keepsZoom]);

  // A linked pane follows the document (L).
  useEffect(() => {
    if (!isLinked || path === null) return;
    void commands.viewerShowing({ path });
  }, [isLinked, path]);

  // The mark, as the session keeps it for the document's folder.
  useEffect(() => {
    if (path === null) return;
    void commands.marksList({ folder: folderOf(path) }).then((names) => {
      setIsMarked(names.includes(name));
    });
  }, [path, name]);

  const saveViewer = (key: string, value: number | boolean) => {
    void commands.settingsSet({
      key: `viewer.${key}`,
      value:
        typeof value === "boolean"
          ? { kind: "bool", value }
          : { kind: "int", value },
    });
  };

  /** Goes to `target`, keeping the page left as a chip to come back to. */
  const jump = (target: number) => {
    const shown = shownRef.current;
    if (shown === null) return;
    const { viewer } = shown;
    const from = viewer.currentPageNumber;
    if (target === from) return;
    setChips((all) =>
      [from, ...all.filter((p) => p !== from && p !== target)].slice(0, CHIPS),
    );
    viewer.currentPageNumber = target;
  };

  const go = (key: MoveKey) => {
    const shown = shownRef.current;
    const stage = stageRef.current;
    if (shown === null || stage === null) return;
    const { viewer } = shown;
    // One column: PageUp and PageDown move a screen, as in any long document.
    if (columns === 1 && (key === "PageUp" || key === "PageDown")) {
      const by = stage.clientHeight * 0.9;
      stage.scrollBy({ top: key === "PageDown" ? by : -by });
      return;
    }
    const target = nextTarget(
      viewer.currentPageNumber,
      columns,
      key,
      viewer.pagesCount,
      cover,
    );
    if (key === "Home" || key === "End") jump(target);
    else viewer.currentPageNumber = target;
  };

  const chooseColumns = (n: Columns) => {
    setColumns(n);
    saveViewer("pdf_columns", n);
  };

  const controls: PdfControls = {
    go,
    zoom: (way) => {
      if (way === "fit") {
        setZoom("fit");
        setLayoutVersion((v) => v + 1);
        return;
      }
      const shown = shownRef.current;
      if (shown === null) return;
      const { viewer } = shown;
      if (way === "actual") viewer.currentScale = 1;
      else if (way === "in") viewer.increaseScale();
      else viewer.decreaseScale();
      setZoom(viewer.currentScale);
    },
    isCover: () => cover,
    toggleCover: () => {
      setCover(!cover);
      saveViewer("pdf_cover", !cover);
    },
    isFullScreen: () => isFullScreen,
    toggleFullScreen: () =>
      void commands.windowToggleFullScreen().then((result) => {
        if (result.status === "ok") setIsFullScreen(result.data);
      }),
    leave: () => {
      if (prompt !== null) setPrompt(null);
      else if (isFullScreen) controls.toggleFullScreen();
      else void commands.windowClose();
    },
    stripShown: () => isStripShown,
    toggleStrip: () => setIsStripShown((s) => !s),
    keepsZoom: () => keepsZoom,
    toggleKeepZoom: () => setKeepsZoom((k) => !k),
    isMarked: () => isMarked,
    toggleMark: () => {
      if (path === null) return;
      void commands
        .marksToggle({ folder: folderOf(path), name })
        .then(setIsMarked);
    },
    rename: () => setPrompt({ kind: "rename", text: name }),
    delete: (permanently) => {
      if (permanently) setPrompt({ kind: "delete" });
      else void deleteShown(false);
    },
    copyPath: () => {
      if (path !== null) {
        void commands.clipboardCopyPaths({
          items: { kind: "paths", paths: [path] },
        });
      }
    },
    copy: () => {
      const text = selectedText();
      if (text !== "") {
        void navigator.clipboard.writeText(text);
      } else if (path !== null) {
        void commands.clipboardCopy({
          items: { kind: "paths", paths: [path] },
          cut: false,
        });
      }
    },
    isLinked: () => isLinked,
    toggleLink: () => {
      if (isLinked) void commands.viewerShowing({ path: null });
      setIsLinked((l) => !l);
    },
  };

  /** Deletes the document and closes the window; the job's card is the main window's. */
  const deleteShown = async (permanently: boolean) => {
    if (path === null) return;
    const job = await startJob(
      { kind: "delete", items: { kind: "paths", paths: [path] }, permanently },
      setProblem,
    );
    if (job !== null) void commands.windowClose();
  };

  const submitPrompt = async (text: string) => {
    const asked = prompt;
    setPrompt(null);
    if (asked?.kind !== "rename" || path === null || text === name) return;
    const renamed = await commands.opsRename({ path, name: text });
    if (renamed.status === "error") {
      setProblem(renamed.error.message);
      return;
    }
    const next = joinPath(folderOf(path), text);
    // The bytes still to read come from the new name, through a new token.
    const reopened = await commands.pdfOpen({ path: next });
    if (reopened.status === "ok") urlRef.current = reopened.data.url;
    setPath(next);
    setName(text);
  };

  useEffect(() => {
    setActivePdf(controls);
    return () => setActivePdf(null);
  });

  // The reader's keys (Part II's "pdf" area); a text box keeps its own.
  const keymap = buildKeymap(listCommands(), settings?.config.keys ?? {});
  useEffect(() => {
    const dispatcher = createDispatcher(keymap, runCommand);
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target;
      const inField =
        target instanceof HTMLInputElement && fieldKeepsKey("text", e);
      if (dispatcher.handle(e, "pdf", inField)) e.preventDefault();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [keymap]);

  const toolbar = pdfToolbar(listCommands());
  const pages = doc?.numPages ?? 0;
  const pressed: Record<string, boolean> = {
    "pdf.cover": cover,
    "pdf.full-screen": isFullScreen,
    "pdf.strip": isStripShown,
    "pdf.keep-zoom": keepsZoom,
    "pdf.mark": isMarked,
    "pdf.link": isLinked,
  };
  const toolButton = (id: string) => {
    const command = getCommand(id);
    if (command === undefined) return null;
    const title = titleOf(command, CTX);
    const lit = pressed[id];
    const glyph = id === "pdf.mark" && isMarked ? "\uE735" : GLYPHS[id];
    return (
      <button
        key={id}
        type="button"
        className="viewer-button"
        aria-label={title}
        aria-pressed={typeof lit === "boolean" ? lit : undefined}
        title={title}
        onClick={() => runCommand(id)}
      >
        {glyph === undefined ? (
          <span className="viewer-button-text">{command.short ?? title}</span>
        ) : (
          <span className="viewer-glyph" aria-hidden="true">
            {glyph}
          </span>
        )}
      </button>
    );
  };
  // The page field after Fit, and the column buttons and page chips before Cover alone:
  // chrome of the reader, not commands (Part II "PDF and books").
  const beforeTools = toolbar.filter((c) => (c.bar ?? 0) <= 50);
  const middle = toolbar.filter((c) => (c.bar ?? 0) > 50 && (c.bar ?? 0) < 67);
  const afterPicker = toolbar.filter((c) => (c.bar ?? 0) >= 67);
  return (
    <div className="viewer pdf" data-full-screen={isFullScreen}>
      {!isFullScreen && (
        <Titlebar
          title={isMarked ? `â˜… ${name}` : name || "Files"}
          showsMenu={false}
        >
          <div
            className="viewer-toolbar"
            role="toolbar"
            aria-label="PDF reader"
          >
            {beforeTools.map((c) => toolButton(c.id))}
            <form
              className="pdf-page-field"
              onSubmit={(e) => {
                e.preventDefault();
                const wanted = Math.round(Number(pageText));
                if (Number.isFinite(wanted) && pages > 0) {
                  jump(Math.min(pages, Math.max(1, wanted)));
                }
                stageRef.current?.focus();
              }}
            >
              <input
                aria-label="Page"
                value={pageText}
                inputMode="numeric"
                spellCheck={false}
                onChange={(e) => setPageText(e.target.value)}
              />
              <span>of {pages}</span>
            </form>
            {middle.map((c) => toolButton(c.id))}
            <fieldset className="pdf-columns" aria-label="Pages to a row">
              {([1, 2, 3, 4, 5] as const).map((n) => (
                <button
                  key={n}
                  type="button"
                  className="viewer-button"
                  aria-pressed={columns === n}
                  title={n === 1 ? "One page to a row" : `${n} pages to a row`}
                  onClick={() => chooseColumns(n)}
                >
                  <span className="viewer-button-text">{n}</span>
                </button>
              ))}
            </fieldset>
            {chips.length > 0 && (
              <fieldset className="pdf-chips" aria-label="Pages visited">
                {chips.map((p) => (
                  <button
                    key={p}
                    type="button"
                    className="pdf-chip"
                    title={`Back to page ${p}`}
                    onClick={() => jump(p)}
                  >
                    {p}
                  </button>
                ))}
              </fieldset>
            )}
            {afterPicker.map((c) => toolButton(c.id))}
          </div>
        </Titlebar>
      )}
      {prompt !== null && (
        <form
          className="viewer-prompt"
          onSubmit={(e) => {
            e.preventDefault();
            const text = new FormData(e.currentTarget).get("text");
            void submitPrompt(typeof text === "string" ? text : "");
          }}
        >
          {prompt.kind === "delete" ? (
            <>
              <span>
                Delete â€œ{name}â€ permanently? It won't go to the recycle bin.
              </span>
              <button
                type="button"
                className="button"
                onClick={() => {
                  setPrompt(null);
                  void deleteShown(true);
                }}
              >
                Delete permanently
              </button>
            </>
          ) : (
            <label className="viewer-prompt-field">
              <span>New name</span>
              <input
                // biome-ignore lint/a11y/noAutofocus: the prompt opened by key wants the text box at once.
                autoFocus
                name="text"
                defaultValue={prompt.text}
                spellCheck={false}
                autoComplete="off"
              />
            </label>
          )}
          <button
            type="button"
            className="button"
            onClick={() => setPrompt(null)}
          >
            Cancel
          </button>
        </form>
      )}
      <div className="pdf-body">
        {problem !== null && (
          <p className="viewer-problem pdf-problem" role="alert">
            {problem}
          </p>
        )}
        {/* pdf.js wants a div to scroll; each page in it is a landmark of its own. */}
        <div
          ref={stageRef}
          className="pdf-stage"
          data-columns={columns}
          data-cover={cover && columns > 1}
          style={{ "--pdf-columns": columns } as CSSProperties}
          // biome-ignore lint/a11y/noNoninteractiveTabindex: the pages scroll with the keys.
          tabIndex={0}
        >
          <div ref={pagesRef} className="pdfViewer" />
        </div>
      </div>
      {isStripShown && doc !== null && (
        <PdfStrip
          doc={doc}
          page={page}
          size={settings?.config.viewer.strip_size ?? 96}
          onChoose={jump}
        />
      )}
      <p className="viewer-status" role="status">
        <span>{pages > 0 ? `Page ${page} of ${pages}` : ""}</span>
        <span>{Math.round(scale * 100)}%</span>
        {readOnly && <span>Read-only</span>}
        {isLinked && <span>Linked to the pane</span>}
      </p>
    </div>
  );
}
