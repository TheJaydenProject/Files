import { useEffect, useMemo, useRef, useState } from "react";
import { commands, type JsonPicture } from "../../bindings";
import { setActiveJsonTree } from "./active-json-tree";
import { applyChanges, historyStep } from "./editor-actions";
import { setStore } from "./editor-store";
import type { JsonTreeControls } from "./json-keys";
import {
  addChange,
  BIG_PAGE,
  type BigNode,
  bigTreeRows,
  containerPaths,
  copyText,
  flattenJson,
  type JsonRow,
  jsonProblem,
  moveChange,
  pasteChange,
  removeRows,
  renameChange,
  valueChange,
} from "./json-tree-model";
import { rowOffsets, scrollToShow, visibleRows } from "./virtual-rows";

/** A row's height, and a picture box's under its row (editor.css sets both). */
const ROW_HEIGHT = 22;
const PICTURE_HEIGHT = 200;
/** zR on a big file opens this many containers at a time: each is read from disk. */
const BIG_OPEN_AT_ONCE = 50;

const notice = (text: string) => setStore({ problem: text });

function isJson(text: string): boolean {
  try {
    JSON.parse(text);
    return true;
  } catch {
    return false;
  }
}

/** Whether a string's preview could be a picture: long, and base64 or a data: URL. */
function mayBePicture(row: JsonRow): boolean {
  return (
    row.kind === "string" &&
    row.preview.length > 64 &&
    /^"(data:image\/|[A-Za-z0-9+/=_-]{60})/.test(row.preview)
  );
}

/** A picture's source from its JSON string (quotes included). */
function pictureSource(value: string, mime: string): string {
  const inner = value.trim().replace(/^"|"$/g, "");
  return inner.startsWith("data:") ? inner : `data:${mime};base64,${inner}`;
}

/** [v: the nearest value (not a container) above row `at`; -1 for none. */
function previousValueRow(rows: readonly JsonRow[], at: number): number {
  for (let i = at - 1; i >= 0; i--) {
    if (rows[i]?.count === null && rows[i]?.moreOf === undefined) return i;
  }
  return -1;
}

function countText(row: JsonRow): string {
  if (row.count === null) return "";
  const word = row.kind === "object" ? "key" : "item";
  return `${row.count} ${word}${row.count === 1 ? "" : "s"}`;
}

/**
 * The JSON and JSONL tree (Alt+T, Part II "Text editor"): each element with its key
 * count, typed values, pictures found in base64 drawn with their path, and the vim-style
 * keys of Part II. A file the editor holds is edited through its text (undo takes an
 * edit back); a file too big to edit is read from disk level by level, read-only.
 */
export function JsonTree(props: {
  /** The text the editor holds; null for a big file read from disk. */
  text: string | null;
  path: string | null;
  isLines: boolean;
  showsPictures: boolean;
}) {
  const { text, path, isLines, showsPictures } = props;
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const [cursor, setCursor] = useState(0);
  const [anchor, setAnchor] = useState(0);
  const [detail, setDetail] = useState<string | null>(null);
  const [editing, setEditing] = useState<{
    kind: "edit" | "rename";
    row: JsonRow;
    text: string;
  } | null>(null);
  const [pictures, setPictures] = useState<
    ReadonlyMap<string, { found: JsonPicture; src: string } | null>
  >(new Map());
  const [loaded, setLoaded] = useState<ReadonlyMap<string, readonly BigNode[]>>(
    new Map(),
  );
  // The levels whose last page is in (a page came back short).
  const [complete, setComplete] = useState<ReadonlySet<string>>(new Set());
  // A big file's top level, counted by Rust (it reads the whole file once).
  const [topTotal, setTopTotal] = useState<number | null>(null);
  const [view, setView] = useState({ top: 0, height: 600 });
  const requested = useRef(new Set<string>());
  const boxRef = useRef<HTMLDivElement>(null);
  const isBig = text === null;

  /** A big file: the next page of a level's children (its first when none is in). */
  const readPage = (level: string, first: number) => {
    if (path === null) return;
    void commands
      .editorJsonChildren({
        path,
        node: level === "" ? null : Number(level),
        first,
        count: BIG_PAGE,
      })
      .then((result) => {
        if (result.status === "error") {
          notice(result.error.message);
          return;
        }
        setLoaded((all) =>
          new Map(all).set(level, [...(all.get(level) ?? []), ...result.data]),
        );
        if (result.data.length < BIG_PAGE) {
          setComplete((all) => new Set(all).add(level));
        }
      });
  };
  const readMore = (level: string) => {
    const key = `${level}@${loaded.get(level)?.length ?? 0}`;
    if (requested.current.has(key)) return;
    requested.current.add(key);
    readPage(level, loaded.get(level)?.length ?? 0);
  };

  // A big file: the top level and each open container, read from disk when first shown.
  const wantedLevels = isBig ? ["", ...open].join("\n") : "";
  // biome-ignore lint/correctness/useExhaustiveDependencies: readPage only reads the path, which is a dependency.
  useEffect(() => {
    if (wantedLevels === "" || path === null) return;
    for (const level of wantedLevels.split("\n")) {
      if (requested.current.has(level)) continue;
      requested.current.add(level);
      readPage(level, 0);
    }
  }, [wantedLevels, path]);

  useEffect(() => {
    if (!isBig || path === null) return;
    let isCurrent = true;
    void commands.editorJsonTotal({ path }).then((result) => {
      if (isCurrent && result.status === "ok") setTopTotal(result.data);
    });
    return () => {
      isCurrent = false;
    };
  }, [isBig, path]);

  const rows = isBig
    ? bigTreeRows(loaded, open, (level) => complete.has(level), topTotal)
    : flattenJson(text, isLines, open);
  // Edits work on the text's offsets: only strict JSON is edited in the tree.
  const problem = useMemo(
    () => (text === null ? null : jsonProblem(text, isLines)),
    [text, isLines],
  );
  const at = Math.max(0, Math.min(cursor, rows.length - 1));
  const row = rows[at];
  const held = Math.max(0, Math.min(anchor, rows.length - 1));
  const first = Math.min(at, held);
  const last = Math.max(at, held);

  // Only the rows in view are drawn: every row is one line, or a line and a picture.
  const offsets = rowOffsets(
    rows.map((r) =>
      pictures.get(`${r.path}@${r.from}`)
        ? ROW_HEIGHT + PICTURE_HEIGHT
        : ROW_HEIGHT,
    ),
  );
  const shown = visibleRows(offsets, view.top, view.height, 20);
  const cursorTop = offsets[at] ?? 0;
  const cursorBottom = offsets[at + 1] ?? cursorTop;

  // Pictures in the strings shown (Part II), found by Rust in each string's base64.
  const wantedPictures = showsPictures
    ? JSON.stringify(
        rows
          .slice(shown.first, shown.last)
          .filter(
            (r) => mayBePicture(r) && !pictures.has(`${r.path}@${r.from}`),
          )
          .slice(0, 20)
          .map((r) => ({ path: r.path, key: r.key, from: r.from, to: r.to })),
      )
    : "[]";
  useEffect(() => {
    const wanted = JSON.parse(wantedPictures) as {
      path: string;
      key: string;
      from: number;
      to: number;
    }[];
    let isCurrent = true;
    for (const w of wanted) {
      const id = `${w.path}@${w.from}`;
      // A big file's node: its value and its whole path read from disk.
      const value =
        text === null
          ? commands
              .editorJsonValue({ path: path ?? "", node: Number(w.path) })
              .then((r) => (r.status === "ok" ? r.data : ""))
          : Promise.resolve(text.slice(w.from, w.to));
      const label =
        text === null
          ? commands
              .editorJsonPath({ path: path ?? "", node: Number(w.path) })
              .then((r) => (r.status === "ok" ? r.data : w.key))
          : Promise.resolve(w.path);
      void Promise.all([value, label]).then(async ([v, where]) => {
        const found = await commands.editorFindPicture({
          value: v,
          path: where,
        });
        if (!isCurrent) return;
        setPictures((all) =>
          new Map(all).set(
            id,
            found === null
              ? null
              : { found, src: pictureSource(v, found.picture.mime) },
          ),
        );
      });
    }
    return () => {
      isCurrent = false;
    };
  }, [wantedPictures, text, path]);

  const readValue = async (r: JsonRow): Promise<string> => {
    if (text !== null) return text.slice(r.from, r.to);
    const result = await commands.editorJsonValue({
      path: path ?? "",
      node: Number(r.path),
    });
    return result.status === "ok" ? result.data : "";
  };
  const canEdit = (): boolean => {
    if (text === null) {
      notice("A file this big opened read-only: its tree can't be edited.");
      return false;
    }
    if (problem !== null) {
      notice(problem);
      return false;
    }
    return true;
  };
  const copy = (value: string) =>
    void commands.editorClipboardSet({ text: value }).then((result) => {
      if (result.status === "error") notice(result.error.message);
    });
  const toggle = (p: string, wanted?: boolean) =>
    setOpen((all) => {
      const next = new Set(all);
      const isOpen = wanted ?? !next.has(p);
      if (isOpen) next.add(p);
      else next.delete(p);
      return next;
    });

  const controls: JsonTreeControls = {
    move: (step, extend) => {
      const next = Math.max(0, Math.min(rows.length - 1, at + step));
      setCursor(next);
      if (!extend) setAnchor(next);
    },
    openValue: () => {
      if (row === undefined) return;
      if (row.moreOf !== undefined) readMore(row.moreOf);
      else if (row.count !== null) toggle(row.path);
      else void readValue(row).then(setDetail);
    },
    edit: () => {
      if (row === undefined || !canEdit()) return;
      void readValue(row).then((value) =>
        setEditing({ kind: "edit", row, text: value }),
      );
    },
    rename: () => {
      if (row === undefined || !canEdit()) return;
      if (row.keyFrom === null) {
        notice("An element of a list has no key to rename.");
        return;
      }
      setEditing({ kind: "rename", row, text: row.key });
    },
    add: (where) => {
      if (row === undefined || text === null || !canEdit()) return;
      if (applyChanges([addChange(text, row, where)]) && where === "after") {
        setCursor(at + 1);
        setAnchor(at + 1);
      }
    },
    paste: (where) => {
      if (row === undefined || text === null || !canEdit()) return;
      void commands.editorClipboardGet().then((result) => {
        const pasted = result.status === "ok" ? (result.data ?? "").trim() : "";
        const inObject = row.keyFrom !== null;
        if (pasted === "" || !isJson(inObject ? `{${pasted}}` : pasted)) {
          notice(
            inObject
              ? 'Paste a member ("key": value, as ym copies one) into an object.'
              : "The clipboard holds no JSON value to paste.",
          );
          return;
        }
        applyChanges([pasteChange(text, row, pasted, where)]);
      });
    },
    copy: (what) => {
      if (row === undefined || row.moreOf !== undefined) return;
      if (what === "path") {
        if (text !== null) {
          copy(row.path);
          return;
        }
        // A big file's node knows only its key: its whole path is read from disk.
        void commands
          .editorJsonPath({ path: path ?? "", node: Number(row.path) })
          .then((result) =>
            copy(result.status === "ok" ? result.data : row.key),
          );
        return;
      }
      if (text === null) {
        void readValue(row).then((v) => copy(what === "key" ? row.key : v));
        return;
      }
      const picked = rows.slice(first, last + 1);
      copy(picked.map((r) => copyText(text, r, what)).join("\n"));
    },
    shift: (step) => {
      if (row === undefined || text === null || !canEdit()) return;
      const changes = moveChange(text, row, step);
      if (changes === null) return;
      if (applyChanges(changes)) {
        setCursor(at + step);
        setAnchor(at + step);
      }
    },
    remove: () => {
      if (row === undefined || text === null || !canEdit()) return;
      // Only the cursor row's siblings go: rows of another container stay.
      const change = removeRows(rows, held, at);
      if (change === null) return;
      applyChanges([change]);
      setAnchor(first);
      setCursor(first);
    },
    history: (way) => {
      if (canEdit()) historyStep(way);
    },
    select: (how) => {
      if (how === "all") {
        setAnchor(0);
        setCursor(rows.length - 1);
      } else {
        setAnchor(at);
      }
    },
    fold: (how) => {
      if (how === "close-all") {
        setOpen(new Set());
        return;
      }
      if (how === "open-all" || how === "open-below") {
        if (text === null) {
          // Each container of a big file is read from disk: a few at a time.
          const closed = rows.filter(
            (r) => r.count !== null && !open.has(r.path),
          );
          if (closed.length > BIG_OPEN_AT_ONCE) {
            notice(
              `A file this big opens ${BIG_OPEN_AT_ONCE} containers at a time, each read from disk: press it again for more.`,
            );
          }
          const more = closed.slice(0, BIG_OPEN_AT_ONCE).map((r) => r.path);
          setOpen((all) => new Set([...all, ...more]));
          return;
        }
        const under = how === "open-all" ? "" : (row?.path ?? "");
        const more = containerPaths(text, isLines, under);
        setOpen((all) => new Set([...all, ...more]));
        return;
      }
      if (row === undefined || row.count === null) return;
      if (how === "close-below") {
        setOpen(
          (all) =>
            new Set(
              [...all].filter(
                (p) => p !== row.path && !p.startsWith(`${row.path}.`),
              ),
            ),
        );
        return;
      }
      toggle(row.path, how === "toggle" ? undefined : how === "open");
    },
    previousValue: () => {
      const found = previousValueRow(rows, at);
      if (found >= 0) {
        setCursor(found);
        setAnchor(found);
      }
    },
  };

  useEffect(() => {
    setActiveJsonTree(controls);
    return () => setActiveJsonTree(null);
  });

  // The cursor's row stays in view (it may not be drawn yet: scrolled by its offset).
  useEffect(() => {
    const box = boxRef.current;
    if (box === null) return;
    const top = scrollToShow(
      [cursorTop, cursorBottom],
      0,
      box.scrollTop,
      box.clientHeight,
    );
    if (top !== box.scrollTop) box.scrollTop = top;
  }, [cursorTop, cursorBottom]);

  // The view's height, for the rows to draw.
  useEffect(() => {
    const box = boxRef.current;
    if (box === null) return;
    const observer = new ResizeObserver(() =>
      setView({ top: box.scrollTop, height: box.clientHeight }),
    );
    observer.observe(box);
    return () => observer.disconnect();
  }, []);

  const submitEdit = (value: string) => {
    if (editing === null) return;
    const change =
      editing.kind === "rename"
        ? renameChange(editing.row, value)
        : valueChange(editing.row, value);
    if (change === null) {
      notice(`“${value}” isn't JSON: a string needs its quotes.`);
      return;
    }
    setEditing(null);
    applyChanges([change]);
    boxRef.current?.focus();
  };

  return (
    <div className="editor-tree-panel">
      {problem !== null && <p className="editor-note">{problem}</p>}
      {editing !== null && (
        <form
          className="editor-prompt"
          onSubmit={(e) => {
            e.preventDefault();
            const value = new FormData(e.currentTarget).get("value");
            submitEdit(typeof value === "string" ? value : "");
          }}
        >
          <label className="editor-prompt-field">
            <span>
              {editing.kind === "rename" ? "New key for" : "New value of"}{" "}
              {editing.row.path}
            </span>
            <input
              // biome-ignore lint/a11y/noAutofocus: i and r open the box to type in.
              autoFocus
              name="value"
              defaultValue={editing.text}
              spellCheck={false}
              autoComplete="off"
              onKeyDown={(e) => {
                if (e.key === "Escape") {
                  e.preventDefault();
                  e.stopPropagation();
                  setEditing(null);
                  boxRef.current?.focus();
                }
              }}
            />
          </label>
        </form>
      )}
      <div
        ref={boxRef}
        className="editor-tree"
        role="tree"
        aria-label="JSON tree"
        aria-multiselectable="true"
        aria-activedescendant={row === undefined ? undefined : `json-row-${at}`}
        tabIndex={0}
        onScroll={(e) =>
          setView({
            top: e.currentTarget.scrollTop,
            height: e.currentTarget.clientHeight,
          })
        }
      >
        <div aria-hidden="true" style={{ height: offsets[shown.first] ?? 0 }} />
        {rows.slice(shown.first, shown.last).map((r, k) => {
          const i = shown.first + k;
          const level = r.moreOf;
          if (level !== undefined) {
            return (
              // biome-ignore lint/a11y/useKeyWithClickEvents: the tree takes the keys for its rows (aria-activedescendant).
              <div
                key={r.path}
                id={`json-row-${i}`}
                data-row={i}
                role="treeitem"
                tabIndex={-1}
                aria-level={r.depth + 1}
                aria-selected={i >= first && i <= last}
                className="editor-tree-row editor-tree-more"
                data-cursor={i === at}
                style={{ paddingLeft: 8 + r.depth * 16 }}
                onClick={() => {
                  setCursor(i);
                  setAnchor(i);
                  readMore(level);
                }}
              >
                {r.preview}
              </div>
            );
          }
          const picture = pictures.get(`${r.path}@${r.from}`) ?? null;
          return (
            // biome-ignore lint/a11y/useKeyWithClickEvents: the tree takes the keys for its rows (aria-activedescendant).
            <div
              key={`${r.path}@${r.from}`}
              id={`json-row-${i}`}
              data-row={i}
              role="treeitem"
              tabIndex={-1}
              aria-level={r.depth + 1}
              aria-expanded={r.count === null ? undefined : open.has(r.path)}
              aria-selected={i >= first && i <= last}
              className="editor-tree-row"
              data-cursor={i === at}
              data-picture={picture !== null}
              style={{ paddingLeft: 8 + r.depth * 16 }}
              onClick={() => {
                setCursor(i);
                setAnchor(i);
                if (r.count !== null) toggle(r.path);
              }}
            >
              <span className="editor-tree-mark" aria-hidden="true">
                {r.count === null ? "" : open.has(r.path) ? "▾" : "▸"}
              </span>
              <span className="editor-tree-key">{r.key}</span>
              <span className="editor-tree-colon">: </span>
              <span className={`editor-tree-value editor-tree-${r.kind}`}>
                {r.preview}
              </span>
              {r.count !== null && (
                <span className="editor-tree-count"> {countText(r)}</span>
              )}
              {picture !== null && (
                <figure className="editor-tree-picture">
                  <figcaption>{picture.found.label}</figcaption>
                  <img
                    alt={picture.found.label}
                    width={Math.min(picture.found.picture.width, 480)}
                    src={picture.src}
                  />
                </figure>
              )}
            </div>
          );
        })}
        <div
          aria-hidden="true"
          style={{
            height: (offsets.at(-1) ?? 0) - (offsets[shown.last] ?? 0),
          }}
        />
        {rows.length === 0 && (
          <p className="editor-folder-empty">
            {isBig ? "Reading…" : "No JSON here to show as a tree."}
          </p>
        )}
      </div>
      {detail !== null && (
        <section className="editor-tree-detail" aria-label="The value">
          <pre>{detail}</pre>
          <button
            type="button"
            className="button"
            onClick={() => setDetail(null)}
          >
            Close
          </button>
        </section>
      )}
    </div>
  );
}
