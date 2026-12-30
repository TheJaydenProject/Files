import "pdfjs-dist/web/pdf_viewer.css";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { PDFDocumentProxy } from "pdfjs-dist";
import type { EventBus, PDFViewer } from "pdfjs-dist/web/pdf_viewer.mjs";
import {
  type CSSProperties,
  useEffect,
  useEffectEvent,
  useRef,
  useState,
} from "react";
import { commands, events, type SettingsDto_Serialize } from "../../bindings";
import { createDispatcher } from "../../commands/dispatcher";
import { buildKeymap } from "../../commands/keymap";
import { getCommand, listCommands, titleOf } from "../../commands/registry";
import { Titlebar } from "../frame/titlebar";
import { onExitQuestionStay } from "../ops/exit-questions";
import { startJob } from "../ops/jobs";
import { setActivePdf } from "./active-pdf";
import {
  InkSaver,
  InkWatch,
  inkHexOf,
  inkWidthOf,
  pdfInkWriter,
  ReaderClose,
  watchInk,
} from "./ink";
import {
  INK_READ_ONLY,
  keepsOwnKeys,
  type PdfControls,
  pdfToolbar,
  readerSkipsKey,
} from "./pdf-commands";
import {
  type Columns,
  columnsOf,
  fitZoom,
  type MoveKey,
  nextTarget,
  PAGE_GAP,
  sizesAtFullScale,
  stageLayout,
} from "./pdf-grid";
import { loadViewerLib, pdfAssets, pdfjs } from "./pdf-lib";
import {
  fetchSource,
  openPdf,
  watchPages,
  whyNotOpened,
  whyPageNotShown,
  whyReadingStopped,
} from "./pdf-load";
import { fractionDown, positionOf, type Resume, resumeOf } from "./pdf-resume";
import { PdfStrip } from "./pdf-strip";
import {
  allText,
  type ContentsNode,
  contentsOf,
  findStatus,
  openPaths,
} from "./pdf-text";
import { ContentsPanel, FindBar, PasswordForm } from "./pdf-tools";
import {
  keepLinksIn,
  PDF_LINK_NOTICE,
  readerViewerOptions,
} from "./pdf-viewer-setup";
import "../viewer/viewer.css";
import "./pdf.css";

const CTX = { area: "pdf" as const };

/** What the prompt under the toolbar asks; "unsaved" after closing couldn't save the ink. */
type Prompt =
  | { kind: "rename"; text: string }
  | { kind: "delete" }
  | { kind: "unsaved"; why: string };

/** pdf.js's editing manager, as far as ink asks of it. */
interface InkEditing {
  /** A stroke is selected. */
  readonly hasSelection: boolean;
  getLayer(pageIndex: number): { commitOrRemove(): boolean } | undefined;
  /** Takes out the selected strokes, or the drawing under way. */
  delete(): void;
  /** Ends the drawing under way on the page shown, keeping it. */
  endCurrentEditing(): void;
}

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
  "pdf.find": "\uE721",
  "pdf.contents": "\uE8FD",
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

/** Ink is saved this long after the last change, so a drawing saves once, not per line. */
const INK_SAVE_DELAY_MS = 600;

/**
 * pdf.js keeps a drawing's strokes to itself until the drawing ends (final review C3):
 * this long after the pen lifts with no new stroke, it ends, and the strokes go to the
 * document to be saved.
 */
const INK_COMMIT_DELAY_MS = 800;

/** Where the reader is goes to Rust this long after the pages stop moving; Rust writes
 * reading.toml at most every 2 s. */
const POSITION_SAVE_DELAY_MS = 400;

/** The zoom that fits `columns` pages to a row in the stage; null before they have a size. */
function fittedScale(
  viewer: PDFViewer,
  stage: HTMLElement,
  columns: Columns,
  cover: boolean,
): number | null {
  // pdf.js starts with no scale, and its page views have no size until it has one.
  if (!(viewer.currentScale > 0)) viewer.currentScale = 1;
  const views = Array.from({ length: viewer.pagesCount }, (_, i) => {
    const view = viewer.getPageView(i) as {
      viewport: { width: number; height: number };
    };
    return view.viewport;
  });
  const sizes = sizesAtFullScale(views, viewer.currentScale);
  if (sizes === null) return null;
  const room = {
    width: stage.clientWidth - 2 * PAGE_GAP,
    height: stage.clientHeight - 2 * PAGE_GAP,
  };
  const fitted = fitZoom(sizes, columns, cover, room);
  return fitted > 0 ? fitted : null;
}

/** Where `page` is in the stage's scrolled pages, and how tall. */
function pageBox(
  stage: HTMLElement,
  page: number,
): { top: number; height: number } | null {
  const view = stage.querySelector<HTMLElement>(
    `.page[data-page-number="${page}"]`,
  );
  if (view === null) return null;
  const box = view.getBoundingClientRect();
  const top = box.top - stage.getBoundingClientRect().top + stage.scrollTop;
  return { top, height: box.height };
}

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

/** Selects the text of the pages shown in `stage` (Ctrl+A). */
function selectShownText(stage: HTMLElement): void {
  const box = stage.getBoundingClientRect();
  const shown = [
    ...stage.querySelectorAll<HTMLElement>(".page .textLayer"),
  ].filter((layer) => {
    const r = layer.getBoundingClientRect();
    return r.bottom > box.top && r.top < box.bottom;
  });
  const first = shown[0];
  const last = shown.at(-1);
  const selection = window.getSelection();
  if (first === undefined || last === undefined || selection === null) return;
  const range = document.createRange();
  range.setStartBefore(first.firstChild ?? first);
  range.setEndAfter(last.lastChild ?? last);
  selection.removeAllRanges();
  selection.addRange(range);
}

/**
 * The PDF reader (DESIGN FR-12, Part II "PDF"): pages from pdf.js, read from Rust in
 * parts, laid out 1 to 5 to a row, the cover alone when asked, the zoom fitted or set.
 */
export function PdfWindow() {
  const [settings, setSettings] = useState<SettingsDto_Serialize | null>(null);
  /** The settings have been asked for: the document opens after, so where it was left
   * wins over the settings' columns. */
  const [isSettled, setIsSettled] = useState(false);
  /** Where the PDF was left, until the pages are laid out and it's shown. */
  const resumeRef = useRef<Resume | null>(null);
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
  const [tool, setTool] = useState<"hand" | "select">("select");
  const [isFindShown, setIsFindShown] = useState(false);
  const [findQuery, setFindQuery] = useState("");
  const [findText, setFindText] = useState("");
  const [contents, setContents] = useState<readonly ContentsNode[] | null>(
    null,
  );
  const [isContentsShown, setIsContentsShown] = useState(false);
  const [contentsOpen, setContentsOpen] = useState<ReadonlySet<string>>(
    new Set(),
  );
  const [contentsWidth, setContentsWidth] = useState(280);
  const [notice, setNotice] = useState<string | null>(null);
  /** The password asked for while the document opens: wrong after a miss. */
  const [password, setPassword] = useState<{ wrong: boolean } | null>(null);
  const answerRef = useRef<((password: string | null) => void) | null>(null);
  const [isInking, setIsInking] = useState(false);
  /** The window's token for the file, renewed by a rename. */
  const tokenRef = useRef("");
  /** What pdf.js read (the saved file starts with it) and the file's time since. */
  const baseRef = useRef({ size: 0, modifiedMs: 0 });
  /** Saves the ink one save at a time, once a writable document is open. */
  const saverRef = useRef<InkSaver | null>(null);
  /** pdf.js's editing manager, once the document shows. */
  const inkEditingRef = useRef<InkEditing | null>(null);
  /** The window's close: X or Esc again while it's under way doesn't start a second save. */
  const [readerClose] = useState(() => new ReaderClose());
  /** Tells Files whether this window holds ink its file doesn't, which quitting asks about. */
  const [inkWatch] = useState(
    () => new InkWatch((unsaved) => void commands.readerMarkInk({ unsaved })),
  );
  /** Rust said the file and its folder can take a save, when ink was first turned on. */
  const isInkCheckedRef = useRef(false);
  /** Bumped when the layout must be worked out again: pages ready, window resized. */
  const [layoutVersion, setLayoutVersion] = useState(0);
  const stageRef = useRef<HTMLDivElement>(null);
  const pagesRef = useRef<HTMLDivElement>(null);
  const shownRef = useRef<Shown | null>(null);
  const urlRef = useRef("");

  // What this window shows, and the settings the reader starts from.
  useEffect(() => {
    void commands
      .settingsGet()
      .then((result) => {
        if (result.status !== "ok") return;
        const viewer = result.data.config.viewer;
        setSettings(result.data);
        setColumns(columnsOf(viewer.pdf_columns));
        setCover(viewer.pdf_cover);
        setKeepsZoom(viewer.keep_zoom);
        setIsContentsShown(viewer.pdf_toc);
        setContentsWidth(viewer.pdf_toc_width);
      })
      .finally(() => setIsSettled(true));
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

  // The document: a token for this window, then pdf.js reading it in parts, then where
  // it was left.
  useEffect(() => {
    if (opened === null || !isSettled) return;
    let isCurrent = true;
    let opening: ReturnType<typeof openPdf> | null = null;
    void commands.pdfOpen({ path: opened }).then((result) => {
      if (!isCurrent) return;
      if (result.status === "error") {
        setProblem(result.error.message);
        return;
      }
      urlRef.current = result.data.url;
      tokenRef.current = result.data.token;
      baseRef.current = {
        size: result.data.size,
        modifiedMs: result.data.modifiedMs,
      };
      setReadOnly(result.data.readOnly);
      const saved = result.data.resume;
      opening = openPdf(
        pdfjs,
        fetchSource(() => urlRef.current, result.data.size),
        {
          assets: pdfAssets,
          askPassword: (wrong) =>
            new Promise<string | null>((resolve) => {
              answerRef.current = resolve;
              setPassword({ wrong });
            }),
          // The file went away while open: the pages still to come can't be read.
          onFailure: (e) => {
            if (isCurrent) setProblem(whyReadingStopped(e));
          },
        },
      );
      opening.done.then(
        (loaded) => {
          if (!isCurrent) return;
          // A page pdf.js can't get stays blank: say which, and why.
          watchPages(loaded, (at, e) => {
            if (isCurrent) setNotice(whyPageNotShown(at, e));
          });
          const resume = resumeOf(saved, loaded.numPages);
          resumeRef.current = resume;
          if (resume !== null) {
            setColumns(resume.columns);
            setZoom(resume.zoom);
          }
          setDoc(loaded);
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
  }, [opened, isSettled]);

  // pdf.js's viewer over the stage, for as long as the document is open.
  useEffect(() => {
    const stage = stageRef.current;
    const pages = pagesRef.current;
    if (doc === null || stage === null || pages === null) return;
    let isCurrent = true;
    void loadViewerLib().then((lib) => {
      if (!isCurrent) return;
      const eventBus = new lib.EventBus();
      // Links out of the PDF are its words, not places to go, as in the books reader.
      const linkService = keepLinksIn(
        new lib.PDFLinkService({ eventBus }),
        () => setNotice(PDF_LINK_NOTICE),
      );
      const findController = new lib.PDFFindController({
        linkService,
        eventBus,
        updateMatchesCountOnProgress: true,
      });
      const viewer = new lib.PDFViewer({
        container: stage,
        viewer: pages,
        eventBus,
        linkService,
        findController,
        ...readerViewerOptions(pdfjs),
      });
      linkService.setViewer(viewer);
      eventBus.on(
        "annotationeditoruimanager",
        (e: { uiManager: InkEditing }) => {
          inkEditingRef.current = e.uiManager;
        },
      );
      // A page that fails to draw stays blank: say which, and why.
      eventBus.on(
        "pagerendered",
        (e: { pageNumber: number; error?: unknown }) => {
          if (isCurrent && e.error != null) {
            setNotice(whyPageNotShown(e.pageNumber, e.error));
          }
        },
      );
      type Matches = { matchesCount: { current: number; total: number } };
      eventBus.on("updatefindmatchescount", (e: Matches) =>
        setFindText(findStatus(e.matchesCount, false)),
      );
      eventBus.on("updatefindcontrolstate", (e: Matches & { state: number }) =>
        setFindText(
          findStatus(e.matchesCount, e.state === lib.FindState.NOT_FOUND),
        ),
      );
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
      findController.setDocument(doc);
    });
    return () => {
      isCurrent = false;
      shownRef.current?.viewer.cleanup();
      shownRef.current = null;
      inkEditingRef.current = null;
    };
  }, [doc]);

  // The layout: columns, the cover alone, and the zoom, fitted to the stage when "fit";
  // then, the first time, where the PDF was left.
  useEffect(() => {
    void layoutVersion;
    const shown = shownRef.current;
    const stage = stageRef.current;
    if (shown === null || stage === null) return;
    const { viewer, scrollModes } = shown;
    const wanted = columns === 1 ? scrollModes.vertical : scrollModes.wrapped;
    if (viewer.scrollMode !== wanted) viewer.scrollMode = wanted;
    const scale =
      zoom === "fit" ? fittedScale(viewer, stage, columns, cover) : zoom;
    if (scale !== null) viewer.currentScale = scale;
    const resume = resumeRef.current;
    if (resume === null) return;
    resumeRef.current = null;
    const box = pageBox(stage, resume.page);
    if (box !== null) stage.scrollTop = box.top + resume.scroll * box.height;
  }, [columns, cover, zoom, layoutVersion]);

  // Where the reader is, kept for next time once the pages stop moving.
  const savePosition = useEffectEvent(() => {
    const stage = stageRef.current;
    // Not before the pages are shown where they were left: that would overwrite it.
    if (stage === null || shownRef.current === null) return;
    if (resumeRef.current !== null) return;
    const box = pageBox(stage, page);
    const scroll =
      box === null ? 0 : fractionDown(box.top, box.height, stage.scrollTop);
    void commands.pdfPosition({
      token: tokenRef.current,
      pos: positionOf(page, scroll, columns, zoom),
    });
  });
  useEffect(() => {
    const stage = stageRef.current;
    if (stage === null || doc === null) return;
    // `columns` and `zoom` are kept as they change, as well as on scrolling.
    void columns;
    void zoom;
    let timer = 0;
    const later = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(savePosition, POSITION_SAVE_DELAY_MS);
    };
    stage.addEventListener("scroll", later, { passive: true });
    later();
    return () => {
      stage.removeEventListener("scroll", later);
      window.clearTimeout(timer);
    };
  }, [doc, columns, zoom]);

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

  // The contents, read the first time the sidebar shows: open at the top, or all the
  // way down with viewer.pdf_toc_full.
  const full = settings?.config.viewer.pdf_toc_full ?? false;
  useEffect(() => {
    if (doc === null || !isContentsShown || contents !== null) return;
    let isCurrent = true;
    void contentsOf(doc).then((nodes) => {
      if (!isCurrent) return;
      setContents(nodes);
      setContentsOpen(new Set(openPaths(nodes, full)));
    });
    return () => {
      isCurrent = false;
    };
  }, [doc, isContentsShown, contents, full]);

  // The Hand tool drags the pages; the text under it can't be picked meanwhile.
  useEffect(() => {
    const stage = stageRef.current;
    if (stage === null || tool !== "hand") return;
    const onDown = (e: PointerEvent) => {
      if (e.button !== 0) return;
      const start = {
        x: e.clientX,
        y: e.clientY,
        left: stage.scrollLeft,
        top: stage.scrollTop,
      };
      stage.setPointerCapture(e.pointerId);
      stage.dataset.dragging = "true";
      const onMove = (m: PointerEvent) => {
        stage.scrollLeft = start.left - (m.clientX - start.x);
        stage.scrollTop = start.top - (m.clientY - start.y);
      };
      const onUp = () => {
        delete stage.dataset.dragging;
        stage.removeEventListener("pointermove", onMove);
        stage.removeEventListener("pointerup", onUp);
      };
      stage.addEventListener("pointermove", onMove);
      stage.addEventListener("pointerup", onUp);
      e.preventDefault();
    };
    stage.addEventListener("pointerdown", onDown);
    return () => stage.removeEventListener("pointerdown", onDown);
  }, [tool]);

  /** Asks pdf.js to find `query`: as typed, or again, forwards or back. */
  const dispatchFind = (
    type: "" | "again",
    query: string,
    previous: boolean,
  ) => {
    shownRef.current?.eventBus.dispatch("find", {
      source: null,
      type,
      query,
      caseSensitive: false,
      entireWord: false,
      highlightAll: true,
      findPrevious: previous,
      matchDiacritics: false,
    });
  };

  /** Gives Rust pdf.js's update after the bytes it read; null once the file holds it. */
  const sendInk = useEffectEvent((tail: Uint8Array): Promise<string | null> => {
    const base = baseRef.current;
    setNotice("Saving the ink…");
    return commands
      .pdfSave({
        token: tokenRef.current,
        baseSize: base.size,
        modifiedMs: base.modifiedMs,
        tail: Array.from(tail),
      })
      .then(
        (result) => {
          if (result.status === "error") {
            setNotice(result.error.message);
            return result.error.message;
          }
          baseRef.current = { ...base, modifiedMs: result.data.modifiedMs };
          setNotice("Ink saved.");
          return null;
        },
        (e: unknown) => {
          const why = `The ink wasn't saved: ${String(e)}`;
          setNotice(why);
          return why;
        },
      );
  });

  /** Ends every drawing under way, keeping it: pdf.js gives its strokes to the document
   * only then. */
  const commitInk = useEffectEvent(() => {
    const editing = inkEditingRef.current;
    if (editing !== null && doc !== null) {
      for (let index = 0; index < doc.numPages; index++) {
        editing.getLayer(index)?.commitOrRemove();
      }
    }
    inkWatch.committed();
  });

  // Ink saves itself shortly after each change, one save at a time, so closing the window
  // loses none.
  useEffect(() => {
    if (doc === null || readOnly) return;
    const saver = new InkSaver(
      pdfInkWriter(doc, baseRef.current.size, sendInk),
    );
    saverRef.current = saver;
    inkWatch.setSaver(saver);
    let timer = 0;
    const stop = watchInk(doc, () => {
      inkWatch.checked();
      window.clearTimeout(timer);
      timer = window.setTimeout(
        () => void saver.save().then(() => inkWatch.checked()),
        INK_SAVE_DELAY_MS,
      );
    });
    return () => {
      stop();
      window.clearTimeout(timer);
      saverRef.current = null;
      // This document's ink went with it (the file read again, or the window closing).
      inkWatch.setSaver(null);
    };
  }, [doc, readOnly, inkWatch]);

  // A drawing ends shortly after the pen lifts with no new stroke, so its strokes are
  // saved even if the window is closed by something that can't wait (Alt+F4).
  useEffect(() => {
    if (!isInking) return;
    let timer = 0;
    const onDown = () => {
      window.clearTimeout(timer);
      inkWatch.drawing();
    };
    const onUp = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(commitInk, INK_COMMIT_DELAY_MS);
    };
    window.addEventListener("pointerdown", onDown, true);
    window.addEventListener("pointerup", onUp, true);
    return () => {
      window.removeEventListener("pointerdown", onDown, true);
      window.removeEventListener("pointerup", onUp, true);
      window.clearTimeout(timer);
    };
  }, [isInking, inkWatch]);

  /** Closes the window once the ink is in the file; when it can't be, says why and stays
   * open, to keep it or to close without saving. */
  const closeAfterSaving = () => {
    readerClose.start({
      save: () => {
        commitInk();
        const saver = saverRef.current;
        return saver === null ? Promise.resolve(null) : saver.save();
      },
      close: () => void commands.windowCloseNow(),
      refused: (why) => {
        void commands.readerCloseKept();
        setPrompt({ kind: "unsaved", why });
      },
    });
  };

  // Left as the last window, the reader closed itself and Rust held the close for an exit
  // question; Files stayed (Cancel), so X, Esc and Alt+F4 close it again (review H2).
  // Its close let Rust forget the ink: an unsaved drawing it was told to close without
  // saving still counts while the window stays (review H1).
  useEffect(
    () =>
      onExitQuestionStay(() => {
        readerClose.held();
        void commands.readerCloseKept();
        inkWatch.report();
      }),
    [readerClose, inkWatch],
  );

  // Files quits anyway (review H1): the ink is saved now, and Files told how that went.
  const onSaveAsked = useEffectEvent(() => {
    commitInk();
    const saver = saverRef.current;
    void (saver === null ? Promise.resolve(null) : saver.save()).then(() =>
      inkWatch.report(),
    );
  });
  useEffect(() => {
    const asked = events
      .readerSaveAsked(getCurrentWindow())
      .listen(() => onSaveAsked());
    return () => {
      void asked.then((stop) => stop());
    };
  }, []);

  // Alt+F4, the taskbar or Windows asking the window to close: the ink is saved first
  // (Rust waits for this page, and closes it anyway if it never answers).
  const onCloseAsked = useEffectEvent(() => {
    void commands.readerCloseAnswer();
    closeAfterSaving();
  });
  useEffect(() => {
    // This window's asks only: a global listener hears an event sent to any window, so
    // closing one reader would close every other one too.
    const asked = events
      .readerCloseAsked(getCurrentWindow())
      .listen(() => onCloseAsked());
    return () => {
      void asked.then((stop) => stop());
    };
  }, []);

  const closeFind = () => {
    setIsFindShown(false);
    shownRef.current?.eventBus.dispatch("findbarclose", { source: null });
    stageRef.current?.focus();
  };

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

  /** Turns ink on, in the settings' colour and width, or off, saving what was drawn. */
  const setInk = (next: boolean) => {
    const shown = shownRef.current;
    if (shown === null) return;
    const { viewer, eventBus } = shown;
    // The drawing under way goes to the document before ink stops.
    if (!next) commitInk();
    viewer.annotationEditorMode = {
      mode: next
        ? pdfjs.AnnotationEditorType.INK
        : pdfjs.AnnotationEditorType.NONE,
    };
    if (next) {
      const config = settings?.config.viewer;
      const params: [number, string | number][] = [
        [
          pdfjs.AnnotationEditorParamsType.INK_COLOR,
          inkHexOf(config?.ink_color ?? ""),
        ],
        [
          pdfjs.AnnotationEditorParamsType.INK_THICKNESS,
          inkWidthOf(config?.ink_width ?? Number.NaN),
        ],
      ];
      for (const [type, value] of params) {
        eventBus.dispatch("switchannotationeditorparams", {
          source: null,
          type,
          value,
        });
      }
    } else {
      void saverRef.current?.save();
    }
    setIsInking(next);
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
      if (isFindShown) closeFind();
      else if (prompt !== null) setPrompt(null);
      else if (isInking) controls.toggleInk();
      else if (isFullScreen) controls.toggleFullScreen();
      else closeAfterSaving();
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
    tool: () => tool,
    setTool,
    find: () => setIsFindShown(true),
    findAgain: (previous) => {
      if (findQuery === "") setIsFindShown(true);
      else dispatchFind("again", findQuery, previous);
    },
    selectAll: () => {
      if (stageRef.current !== null) selectShownText(stageRef.current);
    },
    copyAllText: () => {
      if (doc === null) return;
      const pages = doc.numPages;
      setNotice("Reading the text…");
      void allText(doc, (at) =>
        setNotice(`Reading the text: page ${at} of ${pages}`),
      )
        .then((text) => navigator.clipboard.writeText(text))
        .then(
          () =>
            setNotice(
              pages === 1
                ? "Copied the page's text."
                : `Copied the text of ${pages} pages.`,
            ),
          (e: unknown) => setNotice(`The text wasn't copied: ${String(e)}`),
        );
    },
    contentsShown: () => isContentsShown,
    toggleContents: () => {
      setIsContentsShown(!isContentsShown);
      saveViewer("pdf_toc", !isContentsShown);
    },
    isReadOnly: () => readOnly,
    isInking: () => isInking,
    toggleInk: () => {
      if (shownRef.current === null || readOnly) return;
      if (isInking || isInkCheckedRef.current) {
        setInk(!isInking);
        return;
      }
      // The first time: can the file and its folder take a save? Asked now rather than
      // as the PDF opened, and refused before anything is drawn.
      void commands.pdfInkCheck({ token: tokenRef.current }).then((result) => {
        if (result.status === "error") {
          setReadOnly(true);
          setNotice(result.error.message);
          return;
        }
        isInkCheckedRef.current = true;
        setInk(true);
      });
    },
    deleteInk: () => inkEditingRef.current?.delete(),
    undo: () =>
      shownRef.current?.eventBus.dispatch("editingaction", {
        source: null,
        name: "undo",
      }),
    redo: () =>
      shownRef.current?.eventBus.dispatch("editingaction", {
        source: null,
        name: "redo",
      }),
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
    if (reopened.status === "ok") {
      urlRef.current = reopened.data.url;
      tokenRef.current = reopened.data.token;
    }
    setPath(next);
    setName(text);
  };

  useEffect(() => {
    setActivePdf(controls);
    return () => setActivePdf(null);
  });

  // The reader's keys (Part II's "pdf" area); a field keeps its own, and while inking
  // pdf.js's ink editor answers its own (Del takes out a stroke, never the file).
  const keymap = buildKeymap(listCommands(), settings?.config.keys ?? {});
  useEffect(() => {
    const dispatcher = createDispatcher(keymap, runCommand);
    const onKeyDown = (e: KeyboardEvent) => {
      const ink = {
        isInking,
        hasSelection: inkEditingRef.current?.hasSelection ?? false,
      };
      if (readerSkipsKey(e, ink)) {
        // Esc's repeats stop here; ink's keys go on to pdf.js's editor.
        if (e.key === "Escape") e.preventDefault();
        return;
      }
      const target = e.target instanceof Element ? e.target : null;
      if (dispatcher.handle(e, "pdf", keepsOwnKeys(target))) e.preventDefault();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [keymap, isInking]);

  const toolbar = pdfToolbar(listCommands(), isInking);
  /** Buttons that can't act here, and why: from this render's state, as `pressed`. */
  const why: Record<string, string> = readOnly
    ? { "pdf.ink": INK_READ_ONLY }
    : {};
  const pages = doc?.numPages ?? 0;
  const pressed: Record<string, boolean> = {
    "pdf.hand": tool === "hand",
    "pdf.select": tool === "select",
    "pdf.contents": isContentsShown,
    "pdf.cover": cover,
    "pdf.full-screen": isFullScreen,
    "pdf.strip": isStripShown,
    "pdf.keep-zoom": keepsZoom,
    "pdf.mark": isMarked,
    "pdf.link": isLinked,
    "pdf.ink": isInking,
  };
  const toolButton = (id: string) => {
    const command = getCommand(id);
    if (command === undefined) return null;
    const refused = why[id];
    const title = refused ?? (id === "pdf.ink" ? "Ink" : titleOf(command, CTX));
    const lit = pressed[id];
    const glyph = id === "pdf.mark" && isMarked ? "\uE735" : GLYPHS[id];
    return (
      <button
        key={id}
        type="button"
        className="viewer-button"
        aria-label={title}
        aria-pressed={typeof lit === "boolean" ? lit : undefined}
        disabled={refused !== undefined}
        title={title}
        onClick={() => runCommand(id)}
      >
        {glyph === undefined ? (
          <span className="viewer-button-text">
            {command.short ?? (refused === undefined ? title : "Ink")}
          </span>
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
  /** The grid pdf.css lays the pages out in. */
  const stage = stageLayout(columns, cover);
  return (
    <div className="viewer pdf" data-full-screen={isFullScreen}>
      {!isFullScreen && (
        <Titlebar
          title={isMarked ? `★ ${name}` : name || "Files"}
          showsMenu={false}
          onClose={closeAfterSaving}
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
          {prompt.kind === "unsaved" ? (
            <>
              <span role="alert">
                {prompt.why} The ink drawn since the last save isn't in the
                file.
              </span>
              <button
                type="button"
                className="button"
                onClick={() => {
                  setPrompt(null);
                  void commands.windowCloseNow();
                }}
              >
                Close without saving
              </button>
            </>
          ) : prompt.kind === "delete" ? (
            <>
              <span>
                Delete “{name}” permanently? It won't go to the recycle bin.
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
            {prompt.kind === "unsaved" ? "Keep open" : "Cancel"}
          </button>
        </form>
      )}
      {isFindShown && (
        <FindBar
          query={findQuery}
          status={findQuery === "" ? "" : findText}
          onQuery={(query) => {
            setFindQuery(query);
            dispatchFind("", query, false);
          }}
          onAgain={(previous) => controls.findAgain(previous)}
          onClose={closeFind}
        />
      )}
      <div className="pdf-body">
        {isContentsShown && (
          <ContentsPanel
            nodes={contents}
            open={contentsOpen}
            current={page}
            width={contentsWidth}
            onToggle={(at) =>
              setContentsOpen((all) => {
                const next = new Set(all);
                if (next.has(at)) next.delete(at);
                else next.add(at);
                return next;
              })
            }
            onChoose={jump}
            onResize={(width, done) => {
              setContentsWidth(width);
              if (done) saveViewer("pdf_toc_width", width);
            }}
          />
        )}
        <div className="pdf-pages">
          {problem !== null && (
            <p className="viewer-problem pdf-problem" role="alert">
              {problem}
            </p>
          )}
          {password !== null && (
            <PasswordForm
              key={String(password.wrong)}
              wrong={password.wrong}
              onAnswer={(answer) => {
                setPassword(null);
                answerRef.current?.(answer);
                answerRef.current = null;
              }}
            />
          )}
          {/* pdf.js wants a div to scroll; each page in it is a landmark of its own. */}
          <div
            ref={stageRef}
            className="pdf-stage"
            data-columns={stage.columns}
            data-cover={stage.cover}
            data-tool={tool}
            style={stage.style as CSSProperties}
            // biome-ignore lint/a11y/noNoninteractiveTabindex: the pages scroll with the keys.
            tabIndex={0}
          >
            <div ref={pagesRef} className="pdfViewer" />
          </div>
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
        {notice !== null && <span>{notice}</span>}
      </p>
    </div>
  );
}
