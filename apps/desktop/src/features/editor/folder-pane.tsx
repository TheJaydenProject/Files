import { type KeyboardEvent, useEffect, useState } from "react";
import { commands } from "../../bindings";
import {
  type FolderEntry,
  flattenTree,
  paneTitle,
  parentRow,
  stepRow,
} from "./folder-pane-model";

/** Segoe Fluent Icons for the header's buttons. */
const GLYPHS = { search: "\uE721", newFolder: "\uE8F4", close: "\uE711" };

/**
 * The editor's folder pane (Alt+E, Part II "Text editor"): the folder's name in capitals
 * with search, new-folder and close icons, and its tree; Enter or a click opens a file.
 */
export function FolderPane(props: {
  root: string;
  hidden: boolean;
  width: number;
  /** The file shown in the editor, marked in the tree. */
  current: string | null;
  onOpen: (path: string) => void;
  onFind: () => void;
  onClose: () => void;
  onProblem: (message: string) => void;
}) {
  const { root, hidden, width, current, onOpen, onFind, onClose, onProblem } =
    props;
  const [entries, setEntries] = useState<
    ReadonlyMap<string, readonly FolderEntry[]>
  >(new Map());
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const [cursor, setCursor] = useState(0);
  const [reads, setReads] = useState(0);

  // The root and every open folder, read again when a folder opens, hidden files turn
  // on or off, or a new folder is made.
  // SIMPLIFICATION: each change reads every open folder again, a few dozen at most in
  // practice. Upgrade: read only the folder that opened, keep the rest.
  useEffect(() => {
    void reads;
    let isCurrent = true;
    const folders = [root, ...open];
    void Promise.all(
      folders.map(async (folder) => {
        const result = await commands.editorFolderList({
          path: folder,
          hidden,
        });
        return [folder, result] as const;
      }),
    ).then((results) => {
      if (!isCurrent) return;
      const next = new Map<string, readonly FolderEntry[]>();
      for (const [folder, result] of results) {
        if (result.status === "ok") next.set(folder, result.data);
        else if (folder === root) onProblem(result.error.message);
      }
      setEntries(next);
    });
    return () => {
      isCurrent = false;
    };
  }, [root, open, hidden, reads, onProblem]);

  const rows = flattenTree(root, open, entries);
  const at = Math.min(cursor, rows.length - 1);

  const toggle = (path: string) =>
    setOpen((all) => {
      const next = new Set(all);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const row = rows[at];
    const keys: Record<string, () => void> = {
      ArrowDown: () => setCursor(stepRow(at, rows.length, 1)),
      ArrowUp: () => setCursor(stepRow(at, rows.length, -1)),
      Home: () => setCursor(0),
      End: () => setCursor(rows.length - 1),
      ArrowRight: () => {
        if (row?.isDir === true && !open.has(row.path)) toggle(row.path);
        else if (row?.isDir === true) setCursor(stepRow(at, rows.length, 1));
      },
      ArrowLeft: () => {
        if (row?.isDir === true && open.has(row.path)) {
          toggle(row.path);
          return;
        }
        const parent = parentRow(rows, at);
        if (parent >= 0) setCursor(parent);
      },
      Enter: () => {
        if (row === undefined) return;
        if (row.isDir) toggle(row.path);
        else onOpen(row.path);
      },
    };
    const run = keys[e.key];
    if (run === undefined || e.ctrlKey || e.altKey || e.metaKey) return;
    e.preventDefault();
    run();
  };

  return (
    <nav
      className="editor-folder-pane"
      style={{ width }}
      aria-label="Folder pane"
    >
      <div className="editor-folder-head">
        <span className="editor-folder-title" title={root}>
          {paneTitle(root)}
        </span>
        <button
          type="button"
          className="editor-icon"
          aria-label="Find a file by name (Ctrl+Shift+N)"
          title="Find a file by name (Ctrl+Shift+N)"
          onClick={onFind}
        >
          <span aria-hidden="true">{GLYPHS.search}</span>
        </button>
        <button
          type="button"
          className="editor-icon"
          aria-label="New folder"
          title="New folder"
          onClick={() =>
            void commands.opsNewFolder({ folder: root }).then((result) => {
              if (result.status === "error") onProblem(result.error.message);
              setReads((n) => n + 1);
            })
          }
        >
          <span aria-hidden="true">{GLYPHS.newFolder}</span>
        </button>
        <button
          type="button"
          className="editor-icon"
          aria-label="Close the folder pane (Alt+E)"
          title="Close the folder pane (Alt+E)"
          onClick={onClose}
        >
          <span aria-hidden="true">{GLYPHS.close}</span>
        </button>
      </div>
      <div
        className="editor-folder-tree"
        role="tree"
        aria-label={paneTitle(root)}
        aria-activedescendant={
          rows[at] === undefined ? undefined : `pane-row-${at}`
        }
        tabIndex={0}
        onKeyDown={onKeyDown}
      >
        {rows.map((row, i) => (
          // biome-ignore lint/a11y/useKeyWithClickEvents: the tree takes the keys for its rows (aria-activedescendant).
          <div
            key={row.path}
            id={`pane-row-${i}`}
            role="treeitem"
            tabIndex={-1}
            aria-level={row.depth + 1}
            aria-expanded={row.isDir ? open.has(row.path) : undefined}
            aria-selected={i === at}
            className="editor-folder-row"
            data-current={row.path.toLowerCase() === current?.toLowerCase()}
            style={{ paddingLeft: 8 + row.depth * 14 }}
            onClick={() => {
              setCursor(i);
              if (row.isDir) toggle(row.path);
              else onOpen(row.path);
            }}
          >
            <span className="editor-folder-mark" aria-hidden="true">
              {row.isDir ? (open.has(row.path) ? "▾" : "▸") : ""}
            </span>
            {row.name}
          </div>
        ))}
        {rows.length === 0 && (
          <p className="editor-folder-empty">
            {entries.has(root) ? "This folder is empty." : "Reading…"}
          </p>
        )}
      </div>
    </nav>
  );
}

/** A file's folder: the pane's folder when the pane opens without one. */
export function folderOf(path: string): string {
  const at = path.lastIndexOf("\\");
  return at <= 2 ? path.slice(0, at + 1) : path.slice(0, at);
}
