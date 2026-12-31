import { useEffect, useEffectEvent, useRef, useState } from "react";
import { commands, type SettingsDto_Serialize } from "../../bindings";
import { createDispatcher } from "../../commands/dispatcher";
import { buildKeymap } from "../../commands/keymap";
import { getCommand, listCommands, titleOf } from "../../commands/registry";
import { nameWithShown } from "../../components/label-in-name";
import { Titlebar } from "../frame/titlebar";
import { startJob } from "../ops/jobs";
import type { KeyTarget } from "../pdf/pdf-commands";
import { setActiveBook } from "./active-book";
import {
  type BookControls,
  bookFieldOf,
  bookKeepsKey,
  bookToolbar,
  leaveStep,
} from "./book-commands";
import { guardSection } from "./loader";
import {
  createBookView,
  openBook,
  whyBookNotOpened,
  whyPageDidNotTurn,
} from "./open-book";
import { ReadingSettings } from "./reading-settings";
import {
  type BookKey,
  type BookValues,
  bookCss,
  clampSetting,
  defaultBookValues,
  measurePx,
  PendingSettings,
  valuesOf,
} from "./settings-model";
import { chapterBlocks, nextChapter, ReadAloud, windowsVoice } from "./tts";
import type { FoliateBook, TocItem } from "./vendor/foliate-js/book";
import type { RelocateDetail, View } from "./vendor/foliate-js/view.js";
import "../viewer/viewer.css";
import "./book.css";

const CTX = { area: "book" as const };

/** Where the reader is goes to Rust this long after the pages stop turning; Rust writes
 * reading.toml at most every 2 s. */
const POSITION_SAVE_DELAY_MS = 400;

/** How Ctrl+= and Ctrl+- move the text size (Part II's step for `books.size`). */
const SIZE_STEP = 10;

/** Reading-setting changes are written this long after the last one (a colour dragged). */
const SETTINGS_SAVE_DELAY_MS = 400;

/** A notice in the status line goes after this long. */
const NOTICE_MS = 6000;

/** What the paginator shows above and below the pages: one element per column. */
interface Marginals {
  heads?: HTMLElement[] | null;
  feet?: HTMLElement[] | null;
  page?: number;
  pages?: number;
}

/** The settings value of a reading setting, as settings_set takes it. */
function settingValue(value: string | number | boolean) {
  if (typeof value === "boolean") return { kind: "bool" as const, value };
  if (typeof value === "string") return { kind: "str" as const, value };
  return Number.isInteger(value)
    ? { kind: "int" as const, value }
    : { kind: "float" as const, value };
}

/** Segoe Fluent Icons for the toolbar's buttons that have one. */
const GLYPHS: Record<string, string> = {
  "book.previous": "\uE76B",
  "book.next": "\uE76C",
  "book.larger": "\uE8E8",
  "book.smaller": "\uE8E7",
  "book.fit": "\uE9A6",
  "book.contents": "\uE8FD",
  "book.read-aloud": "\uE767",
  "book.mark": "\uE734",
  "book.rename": "\uE8AC",
  "book.delete": "\uE74D",
  "book.copy-path": "\uE8C8",
  "book.copy": "\uE8C8",
  "book.link": "\uE71B",
};

/** What the prompt under the toolbar asks. */
type Prompt = { kind: "rename"; text: string } | { kind: "delete" };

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

/** The contents as nested lists; the chapter being read is marked. */
function BookContents({
  items,
  current,
  onChoose,
}: {
  items: readonly TocItem[];
  current: string | null;
  onChoose(href: string): void;
}) {
  const list = (level: readonly TocItem[]) => (
    <ul>
      {level.map((item) => (
        <li key={`${item.href}|${item.label}`}>
          <button
            type="button"
            className="book-contents-entry"
            aria-current={item.href === current ? "true" : undefined}
            onClick={() => onChoose(item.href)}
          >
            {item.label.trim() || item.href}
          </button>
          {item.subitems != null && item.subitems.length > 0
            ? list(item.subitems)
            : null}
        </li>
      ))}
    </ul>
  );
  return (
    <nav className="book-contents" aria-label="Contents">
      {items.length === 0 ? (
        <p className="book-contents-empty">This book has no contents.</p>
      ) : (
        list(items)
      )}
    </nav>
  );
}

/**
 * The books reader (DESIGN FR-13, Part II "Books"): foliate-js lays the book out in its
 * frames, its files read from Rust through the window's token; a book's own scripts
 * never run.
 */
export function BookWindow() {
  const [settings, setSettings] = useState<SettingsDto_Serialize | null>(null);
  const [isSettled, setIsSettled] = useState(false);
  /** The file the window opened; a rename opens the book again at its new name. */
  const [opened, setOpened] = useState<string | null>(null);
  const [path, setPath] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const [location, setLocation] = useState<RelocateDetail | null>(null);
  const [toc, setToc] = useState<readonly TocItem[]>([]);
  const [isFixedLayout, setIsFixedLayout] = useState(false);
  const [isContentsShown, setIsContentsShown] = useState(false);
  const [columns, setColumns] = useState<1 | 2>(1);
  const [isScrolled, setIsScrolled] = useState(false);
  /** The reading settings (`[books]`), each in its range. */
  const [books, setBooks] = useState<BookValues>(defaultBookValues);
  const [isSettingsShown, setIsSettingsShown] = useState(false);
  const [isReading, setIsReading] = useState(false);
  /** Read aloud, while it reads. */
  const readingRef = useRef<ReadAloud | null>(null);
  /** When this book was read before this opening; null the first time. */
  const [lastReadMs, setLastReadMs] = useState<number | null>(null);
  const [zoom, setZoom] = useState<"fit-page" | "fit-width">("fit-page");
  const [isFullScreen, setIsFullScreen] = useState(false);
  const [isMarked, setIsMarked] = useState(false);
  const [isLinked, setIsLinked] = useState(false);
  const [prompt, setPrompt] = useState<Prompt | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  /** The progress line's place while it's dragged or stepped; null follows the book. */
  const [slider, setSlider] = useState<number | null>(null);
  const hostRef = useRef<HTMLDivElement>(null);
  const viewRef = useRef<View | null>(null);
  /** Reading-setting changes not written yet, and the timer that writes them. */
  const [pending] = useState(() => new PendingSettings());
  const pendingTimerRef = useRef(0);
  /** Where the keys were before Reading settings opened, to give them back after. */
  const settingsReturnRef = useRef<HTMLElement | null>(null);
  /** The window's token for the book, for its position. */
  const tokenRef = useRef("");
  /** Where the reader is, kept across opening the book again after a rename. */
  const cfiRef = useRef<string | null>(null);

  // What this window shows, and the settings the reader starts from.
  useEffect(() => {
    void commands
      .settingsGet()
      .then((result) => {
        if (result.status !== "ok") return;
        const viewer = result.data.config.viewer;
        setSettings(result.data);
        setColumns(viewer.book_columns === 2 ? 2 : 1);
        setIsScrolled(viewer.book_flow === "scrolled");
        setBooks(valuesOf(result.data.config.books));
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

  /** The chapter's title above the pages and the page's place below them, as the
   * Header and footer settings ask. */
  const showMarginals = useEffectEvent((detail: RelocateDetail | null) => {
    const renderer = viewRef.current?.renderer as Marginals | undefined;
    // Before the first page is laid out there's nothing to mark, nor pages to count
    // (the paginator's page count needs a page).
    if (renderer === undefined || detail === null) return;
    const chapter = detail.tocItem?.label?.trim() ?? "";
    for (const [at, head] of (renderer.heads ?? []).entries()) {
      head.textContent = books.chapter_title && at === 0 ? chapter : "";
    }
    const feet = renderer.feet ?? [];
    // Scrolled, there are no feet: nor a page count to read.
    if (feet.length === 0) return;
    // The paginator counts a blank page before and after the chapter's own.
    const pages = (renderer.pages ?? 2) - 2;
    const page = renderer.page ?? 0;
    const place =
      books.page_progress && pages > 0
        ? `Page ${page} of ${pages} · ${Math.max(0, pages - page)} left in the chapter · ${Math.round(detail.fraction * 100)}%`
        : "";
    for (const [at, foot] of feet.entries()) {
      foot.textContent = at === feet.length - 1 ? place : "";
    }
  });

  const onRelocate = useEffectEvent((detail: RelocateDetail) => {
    setLocation(detail);
    setSlider(null);
    cfiRef.current = detail.cfi;
    showMarginals(detail);
  });

  /** Lays the book out as the reader is set now: paginated or scrolled, one column or
   * two, the reading settings; a comic's zoom. */
  const applyLayout = useEffectEvent(() => {
    const view = viewRef.current;
    if (view === null) return;
    const { renderer } = view;
    if (view.isFixedLayout) {
      renderer.setAttribute("zoom", zoom);
      return;
    }
    renderer.setAttribute("flow", isScrolled ? "scrolled" : "paginated");
    renderer.setAttribute("max-column-count", String(columns));
    renderer.setAttribute("margin", `${books.margin}px`);
    renderer.setAttribute("gap", `${books.gap}%`);
    renderer.setAttribute("max-inline-size", `${measurePx(books)}px`);
    renderer.setStyles?.(bookCss(books));
    showMarginals(view.lastLocation ?? null);
  });

  /** Writes the reading settings changed since the last write; says a refusal. */
  const writeSettings = () => {
    window.clearTimeout(pendingTimerRef.current);
    void pending
      .write((key, value) =>
        commands
          .settingsSet({ key, value: settingValue(value) })
          .then((result) =>
            result.status === "error" ? result.error.message : null,
          ),
      )
      .then((refused) => {
        if (refused !== null) setNotice(refused);
      });
  };

  /**
   * Changes a reading setting: shown at once, and kept in `[books]` once the changes
   * stop for a moment (a colour picker dragged writes once).
   */
  const setBook = (key: BookKey, value: string | number | boolean) => {
    const kept = clampSetting(`books.${key}`, value);
    setBooks((now) => ({ ...now, [key]: kept }));
    pending.set(`books.${key}`, kept);
    window.clearTimeout(pendingTimerRef.current);
    pendingTimerRef.current = window.setTimeout(
      writeSettings,
      SETTINGS_SAVE_DELAY_MS,
    );
  };

  // What's still waiting is written as the window closes.
  const flushSettings = useEffectEvent(writeSettings);
  useEffect(() => () => flushSettings(), []);

  // A notice says its piece, then goes.
  useEffect(() => {
    if (notice === null) return;
    const timer = window.setTimeout(() => setNotice(null), NOTICE_MS);
    return () => window.clearTimeout(timer);
  }, [notice]);

  // The book: a token for this window, foliate-js laying it out, then where it was left.
  useEffect(() => {
    const host = hostRef.current;
    if (opened === null || !isSettled || host === null) return;
    let isCurrent = true;
    let view: View | null = null;
    let book: FoliateBook | null = null;
    const bookName = opened.slice(opened.lastIndexOf("\\") + 1);
    void (async () => {
      const result = await commands.bookOpen({ path: opened });
      if (!isCurrent) return;
      if (result.status === "error") {
        setProblem(result.error.message);
        return;
      }
      tokenRef.current = result.data.token;
      setLastReadMs(result.data.lastReadMs);
      book = await openBook(result.data, bookName);
      const shown = await createBookView();
      if (!isCurrent) {
        book.destroy?.();
        return;
      }
      view = shown;
      view.className = "book-view";
      view.addEventListener("relocate", (e) =>
        onRelocate((e as CustomEvent<RelocateDetail>).detail),
      );
      host.append(view);
      await view.open(book);
      viewRef.current = view;
      setIsFixedLayout(view.isFixedLayout);
      setToc(book.toc ?? []);
      // Laid out before its first page loads, so that page isn't laid out twice.
      applyLayout();
      const resume = cfiRef.current ?? result.data.resume?.cfi ?? null;
      await view.init({ lastLocation: resume, showTextStart: false });
    })().catch((e: unknown) => {
      if (isCurrent) setProblem(whyBookNotOpened(e));
    });
    return () => {
      isCurrent = false;
      // The voice stops with the book it reads.
      readingRef.current?.stop();
      readingRef.current = null;
      setIsReading(false);
      viewRef.current = null;
      view?.close();
      view?.remove();
      book?.destroy?.();
    };
  }, [opened, isSettled]);

  // Laid out again whenever one of its settings changes.
  useEffect(() => {
    void isScrolled;
    void columns;
    void books;
    void zoom;
    applyLayout();
  }, [isScrolled, columns, books, zoom]);

  // Where the reader is, kept for next time once the pages stop turning.
  const savePosition = useEffectEvent(() => {
    if (location === null || tokenRef.current === "") return;
    void commands.bookPosition({
      token: tokenRef.current,
      pos: { cfi: location.cfi, progress: location.fraction },
    });
  });
  useEffect(() => {
    if (location === null) return;
    const timer = window.setTimeout(savePosition, POSITION_SAVE_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [location]);

  // A linked pane follows the book (L).
  useEffect(() => {
    if (!isLinked || path === null) return;
    void commands.viewerShowing({ path });
  }, [isLinked, path]);

  // The contents opened (F4) take the keys, at the chapter being read.
  useEffect(() => {
    if (!isContentsShown) return;
    const list = document.querySelector<HTMLElement>(".book-contents");
    const entry =
      list?.querySelector<HTMLElement>('[aria-current="true"]') ??
      list?.querySelector<HTMLElement>(".book-contents-entry");
    entry?.focus();
  }, [isContentsShown]);

  // The mark, as the session keeps it for the book's folder.
  useEffect(() => {
    if (path === null) return;
    void commands.marksList({ folder: folderOf(path) }).then((names) => {
      setIsMarked(names.includes(name));
    });
  }, [path, name]);

  const saveViewer = (key: string, value: number | string) => {
    void commands.settingsSet({
      key: `viewer.${key}`,
      value:
        typeof value === "string"
          ? { kind: "str", value }
          : { kind: "int", value },
    });
  };

  /** The text selected in the book's pages, if any. */
  const selectedText = (): string => {
    const contents = viewRef.current?.renderer.getContents() ?? [];
    for (const { doc } of contents) {
      const text = doc.getSelection()?.toString() ?? "";
      if (text !== "") return text;
    }
    return window.getSelection()?.toString() ?? "";
  };

  const turn = (way: "previous" | "next" | "left" | "right") => {
    const view = viewRef.current;
    if (view === null) return;
    const turned =
      way === "previous"
        ? view.prev()
        : way === "next"
          ? view.next()
          : way === "left"
            ? view.goLeft()
            : view.goRight();
    void turned.catch((e: unknown) => setNotice(whyPageDidNotTurn(e)));
  };

  /** Goes where the progress line was dragged or stepped to; it follows the book again
   * once the book has moved. */
  const goToSlider = (value: number) => {
    void viewRef.current?.goToFraction(value / 1000);
  };

  /** Closes Reading settings, giving the keys back to where they were. */
  const closeSettings = () => {
    setIsSettingsShown(false);
    const back = settingsReturnRef.current;
    settingsReturnRef.current = null;
    if (back?.isConnected === true) back.focus();
  };

  const controls: BookControls = {
    previous: () => turn("previous"),
    next: () => turn("next"),
    left: () => turn("left"),
    right: () => turn("right"),
    start: () => void viewRef.current?.goToFraction(0),
    end: () => void viewRef.current?.goToFraction(1),
    // books.size, changed as the book is read (Part II): Fit puts it back to 100 %.
    textSize: (way) =>
      setBook(
        "size",
        way === "reset"
          ? defaultBookValues().size
          : books.size + (way === "larger" ? SIZE_STEP : -SIZE_STEP),
      ),
    zoom: () => {
      if (isFixedLayout) {
        setZoom((z) => (z === "fit-page" ? "fit-width" : "fit-page"));
      } else {
        setNotice("Zoom is for comics and fixed-layout books.");
      }
    },
    contentsShown: () => isContentsShown,
    toggleContents: () => setIsContentsShown(!isContentsShown),
    back: () => viewRef.current?.history.back(),
    forward: () => viewRef.current?.history.forward(),
    columns: () => columns,
    setColumns: (n) => {
      setColumns(n);
      saveViewer("book_columns", n);
    },
    isScrolled: () => isScrolled,
    toggleScrolled: () => {
      setIsScrolled(!isScrolled);
      saveViewer("book_flow", isScrolled ? "paginated" : "scrolled");
    },
    settingsShown: () => isSettingsShown,
    toggleSettings: () => {
      if (isSettingsShown) {
        closeSettings();
        return;
      }
      settingsReturnRef.current =
        document.activeElement instanceof HTMLElement
          ? document.activeElement
          : null;
      setIsSettingsShown(true);
    },
    isReadingAloud: () => isReading,
    readAloud: () => {
      if (isReading) {
        controls.stopReading();
        return;
      }
      const view = viewRef.current;
      if (view === null) return;
      // The first chapter from the page shown; the ones after from their start.
      let isFirst = true;
      const reading = new ReadAloud(
        windowsVoice(),
        () => {
          const blocks = chapterBlocks(view, isFirst);
          isFirst = false;
          return blocks;
        },
        () => nextChapter(view),
      );
      reading.lang = view.language.canonical;
      reading.onEnd = () => {
        readingRef.current = null;
        setIsReading(false);
      };
      // A voice that fails stops the reading, and says why.
      reading.onFailed = (why) => {
        readingRef.current = null;
        setIsReading(false);
        setNotice(why);
      };
      readingRef.current = reading;
      setIsReading(true);
      void reading.start().catch((e: unknown) => {
        setNotice(`Reading aloud stopped: ${String(e)}`);
        reading.stop();
        setIsReading(false);
      });
    },
    stopReading: () => {
      readingRef.current?.stop();
      readingRef.current = null;
      setIsReading(false);
    },
    isFullScreen: () => isFullScreen,
    toggleFullScreen: () =>
      void commands.windowToggleFullScreen().then((result) => {
        if (result.status === "ok") setIsFullScreen(result.data);
      }),
    leave: () => {
      const step = leaveStep({
        prompt: prompt !== null,
        settings: isSettingsShown,
        contents: isContentsShown,
        reading: isReading,
        fullScreen: isFullScreen,
      });
      if (step === "prompt") setPrompt(null);
      else if (step === "settings") closeSettings();
      else if (step === "contents") setIsContentsShown(false);
      else if (step === "reading") controls.stopReading();
      else if (step === "full-screen") controls.toggleFullScreen();
      else void commands.windowClose();
    },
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

  /**
   * Deletes the book and closes the window; the job's card is the main window's. A
   * refusal goes in the status line, not over the page (final review B-1).
   */
  const deleteShown = async (permanently: boolean) => {
    if (path === null) return;
    const job = await startJob(
      { kind: "delete", items: { kind: "paths", paths: [path] }, permanently },
      setNotice,
    );
    if (job !== null) void commands.windowClose();
  };

  const submitPrompt = async (text: string) => {
    const asked = prompt;
    setPrompt(null);
    if (asked?.kind !== "rename" || path === null || text === name) return;
    const renamed = await commands.opsRename({ path, name: text });
    if (renamed.status === "error") {
      setNotice(renamed.error.message);
      return;
    }
    const next = joinPath(folderOf(path), text);
    setPath(next);
    setName(text);
    // The book's parts are read through its name: it opens again where it was.
    setOpened(next);
  };

  useEffect(() => {
    setActiveBook(controls);
    return () => setActiveBook(null);
  });

  // The reader's keys (Part II's "book" area), in the window and in the book's pages. A
  // box, the reading settings, the contents and the progress line keep the keys they
  // use; Esc still steps back from any of them.
  const keymap = buildKeymap(listCommands(), settings?.config.keys ?? {});
  useEffect(() => {
    const dispatcher = createDispatcher(keymap, runCommand);
    const onKeyDown = (e: KeyboardEvent) => {
      // Read by shape: a key pressed in a book's page comes from its frame's own realm.
      const target = e.target as KeyTarget | null;
      const inField = bookKeepsKey(bookFieldOf(target), e);
      if (dispatcher.handle(e, "book", inField)) e.preventDefault();
    };
    window.addEventListener("keydown", onKeyDown);
    const host = hostRef.current;
    // A page's frame keeps the keys pressed in it (they're the reader's too) and has no
    // menu of its own.
    const onLoad = (e: Event) =>
      guardSection((e as CustomEvent<{ doc: Document }>).detail.doc, onKeyDown);
    host?.addEventListener("load", onLoad, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      host?.removeEventListener("load", onLoad, true);
    };
  }, [keymap]);

  // Links out of the book are the book's words, not places to go: they stay closed.
  useEffect(() => {
    const host = hostRef.current;
    if (host === null) return;
    const onExternal = (e: Event) => {
      e.preventDefault();
      setNotice("Links out of a book don't open from the reader.");
    };
    host.addEventListener("external-link", onExternal, true);
    return () => host.removeEventListener("external-link", onExternal, true);
  }, []);

  const toolbar = bookToolbar(listCommands(), isFixedLayout);
  const pressed: Record<string, boolean> = {
    "book.contents": isContentsShown,
    "book.one-column": columns === 1,
    "book.two-columns": columns === 2,
    "book.scrolled": isScrolled,
    "book.settings": isSettingsShown,
    "book.read-aloud": isReading,
    "book.mark": isMarked,
    "book.link": isLinked,
  };
  const toolButton = (id: string) => {
    const command = getCommand(id);
    if (command === undefined) return null;
    const title = titleOf(command, CTX);
    const lit = pressed[id];
    const glyph = id === "book.mark" && isMarked ? "\uE735" : GLYPHS[id];
    const shown = command.short ?? title;
    return (
      <button
        key={id}
        type="button"
        className="viewer-button"
        aria-label={glyph === undefined ? nameWithShown(title, shown) : title}
        aria-pressed={typeof lit === "boolean" ? lit : undefined}
        title={title}
        onClick={() => runCommand(id)}
      >
        {glyph === undefined ? (
          <span className="viewer-button-text">{shown}</span>
        ) : (
          <span className="viewer-glyph" aria-hidden="true">
            {glyph}
          </span>
        )}
      </button>
    );
  };
  const percent =
    location === null ? null : Math.round(location.fraction * 100);
  return (
    <div className="viewer book" data-full-screen={isFullScreen}>
      {!isFullScreen && (
        <Titlebar
          title={isMarked ? `★ ${name}` : name || "Files"}
          showsMenu={false}
        >
          <div
            className="viewer-toolbar"
            role="toolbar"
            aria-label="Books reader"
          >
            {toolbar.map((c) => toolButton(c.id))}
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
            Cancel
          </button>
        </form>
      )}
      <div className="book-body">
        {isContentsShown && (
          <BookContents
            items={toc}
            current={location?.tocItem?.href ?? null}
            onChoose={(href) => void viewRef.current?.goTo(href)}
          />
        )}
        <div className="book-pages">
          {problem !== null && (
            <p className="viewer-problem book-problem" role="alert">
              {problem}
            </p>
          )}
          <div ref={hostRef} className="book-host" />
          {isSettingsShown && (
            <ReadingSettings
              values={books}
              progress={
                location === null
                  ? null
                  : {
                      chapter: location.tocItem?.label?.trim() ?? "",
                      fraction: location.fraction,
                    }
              }
              lastReadMs={lastReadMs}
              onChange={setBook}
              onClose={closeSettings}
            />
          )}
        </div>
      </div>
      {books.progress_line && location !== null && !isFullScreen && (
        // One element for the whole reading, so it keeps the keys as the pages turn; it
        // moves the book only when it's dragged or stepped (final review B-7).
        <input
          className="book-progress-line"
          type="range"
          min={0}
          max={1000}
          value={slider ?? Math.round(location.fraction * 1000)}
          aria-label="Progress: click or drag to go there"
          aria-valuetext={`${Math.round((slider ?? location.fraction * 1000) / 10)}%`}
          title="Click or drag to go there"
          onChange={(e) => setSlider(Number(e.currentTarget.value))}
          onPointerUp={(e) => goToSlider(Number(e.currentTarget.value))}
          onKeyUp={(e) => {
            if (bookKeepsKey("slider", e.nativeEvent)) {
              goToSlider(Number(e.currentTarget.value));
            }
          }}
        />
      )}
      <p className="viewer-status" role="status">
        <span>{location?.tocItem?.label?.trim() ?? ""}</span>
        <span>{percent === null ? "" : `${percent}%`}</span>
        {books.size !== defaultBookValues().size && (
          <span>Text {books.size}%</span>
        )}
        {isLinked && <span>Linked to the pane</span>}
        {notice !== null && <span>{notice}</span>}
      </p>
    </div>
  );
}
