import { useEffect, useRef, useState } from "react";
import { commands, type JsonPicture, type NodeView } from "../../bindings";
import { setActiveJsonTree } from "./active-json-tree";
import { applyChanges, historyStep } from "./editor-actions";
import { setStore } from "./editor-store";
import type { JsonTreeControls } from "./json-keys";
import {
  addChange,
  containerPaths,
  copyText,
  flattenJson,
  type JsonRow,
  moveChange,
  removeChange,
  renameChange,
  valueChange,
} from "./json-tree-model";

/** A row of a big file's tree (read from Rust), shaped like an in-memory one. */
function rowOfView(view: NodeView, depth: number, level: string): JsonRow {
  return {
    path: String(view.node),
    key: view.key,
    kind: view.kind,
    preview: view.preview,
    count: view.childCount ?? null,
    depth,
    from: -1,
    to: -1,
    memberFrom: -1,
    memberTo: -1,
    keyFrom: null,
    keyTo: null,
    prev: null,
    next: null,
    isRecord: level === "",
  };
}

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
    if (rows[i]?.count === null) return i;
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
  const [loaded, setLoaded] = useState<
    ReadonlyMap<string, readonly NodeView[]>
  >(new Map());
  const requested = useRef(new Set<string>());
  const boxRef = useRef<HTMLDivElement>(null);
  const isBig = text === null;

  // A big file: the top level and each open container, read from disk when first shown.
  const wantedLevels = isBig ? ["", ...open].join("\n") : "";
  useEffect(() => {
    if (wantedLevels === "" || path === null) return;
    for (const level of wantedLevels.split("\n")) {
      if (requested.current.has(level)) continue;
      requested.current.add(level);
      void commands
        .editorJsonChildren({
          path,
          node: level === "" ? null : Number(level),
          first: 0,
          count: 5000,
        })
        .then((result) => {
          if (result.status === "error") {
            notice(result.error.message);
            return;
          }
          setLoaded((all) => new Map(all).set(level, result.data));
        });
    }
  }, [wantedLevels, path]);

  const bigRows = (): JsonRow[] => {
    const rows: JsonRow[] = [];
    const add = (level: string, depth: number) => {
      for (const view of loaded.get(level) ?? []) {
        const row = rowOfView(view, depth, level);
        rows.push(row);
        if (view.childCount !== null && open.has(row.path)) {
          add(row.path, depth + 1);
        }
      }
    };
    add("", 0);
    return rows;
  };
  const rows = isBig ? bigRows() : flattenJson(text, isLines, open);
  const at = Math.max(0, Math.min(cursor, rows.length - 1));
  const row = rows[at];
  const held = Math.max(0, Math.min(anchor, rows.length - 1));
  const first = Math.min(at, held);
  const last = Math.max(at, held);

  // Pictures in the strings shown (Part II), found by Rust in each string's base64.
  const wantedPictures = showsPictures
    ? JSON.stringify(
        rows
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
      const value =
        text === null
          ? commands
              .editorJsonValue({ path: path ?? "", node: Number(w.path) })
              .then((r) => (r.status === "ok" ? r.data : ""))
          : Promise.resolve(text.slice(w.from, w.to));
      void value.then(async (v) => {
        const found = await commands.editorFindPicture({
          value: v,
          path: text === null ? w.key : w.path,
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
    }
    return text !== null;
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
      if (row.count !== null) toggle(row.path);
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
        applyChanges([
          where === "after"
            ? { from: row.memberTo, to: row.memberTo, insert: `, ${pasted}` }
            : {
                from: row.memberFrom,
                to: row.memberFrom,
                insert: `${pasted}, `,
              },
        ]);
      });
    },
    copy: (what) => {
      if (row === undefined) return;
      if (what === "path") {
        copy(text === null ? row.key : row.path);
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
      const picked = rows
        .slice(first, last + 1)
        .filter((r) => r.depth === row.depth);
      const start = removeChange(text, picked[0] ?? row);
      const end = removeChange(text, picked.at(-1) ?? row);
      applyChanges([
        {
          from: Math.min(start.from, end.from),
          to: Math.max(start.to, end.to),
          insert: "",
        },
      ]);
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
        const under = how === "open-all" ? "" : (row?.path ?? "");
        const more =
          text === null
            ? rows.filter((r) => r.count !== null).map((r) => r.path)
            : containerPaths(text, isLines, under);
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

  useEffect(() => {
    boxRef.current
      ?.querySelector(`[data-row="${at}"]`)
      ?.scrollIntoView({ block: "nearest" });
  }, [at]);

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
      >
        {rows.map((r, i) => {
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
