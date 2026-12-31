import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import { commands, type DriveDto, events, type GitBadge } from "../../bindings";
import { formatSize } from "../../lib/format-size";
import { GitMark } from "../panes/git-badge";
import { computeWindow } from "../panes/virtual-window";
import {
  childKey,
  type Favourite,
  gitBadgesByPlace,
  isInside,
  isTreeKey,
  spokenName,
  type TreeNode,
  treeModel,
} from "./tree-model";
import "./tree.css";

const ROW_HEIGHT = 24;
const OVERSCAN = 8;

interface TreeProps {
  home: string;
  /** The source pane's folder; the tree follows it when `follow` is on. */
  activePath: string | null;
  follow: boolean;
  /** Changes when `[folders]` shows other folders or `[git]` changes; every folder is
   * read again then. */
  filterKey: string;
  favourites: readonly Favourite[];
  /** Opens a folder in the source pane. */
  onOpen(place: string): void;
  onClose(): void;
}

function without(set: ReadonlySet<string>, id: string): Set<string> {
  const next = new Set(set);
  next.delete(id);
  return next;
}

/** A folder's subfolders' git states, as a tab there would show them; null on failure. */
async function readBadges(
  place: string,
  names: readonly string[],
): Promise<(GitBadge | null)[] | null> {
  if (names.length === 0) return null;
  const result = await commands.gitBadges({ folder: place, names: [...names] });
  return result.status === "ok" ? result.data : null;
}

/** `now` with `place`'s subfolders' badges replaced by `states`. */
function withBadges(
  now: ReadonlyMap<string, GitBadge>,
  place: string,
  names: readonly string[],
  states: readonly (GitBadge | null)[],
): ReadonlyMap<string, GitBadge> {
  const next = new Map(now);
  for (const name of names) next.delete(childKey(place, name));
  for (const [key, state] of gitBadgesByPlace(place, names, states)) {
    next.set(key, state);
  }
  return next;
}

/** The row above `index` one level up: its parent in the tree. */
function parentOf(rows: readonly TreeNode[], index: number): number {
  const depth = rows[index]?.depth ?? 0;
  for (let i = index - 1; i >= 0; i--) {
    if ((rows[i]?.depth ?? 0) < depth) return i;
  }
  return -1;
}

/**
 * The folder tree (DESIGN Part II, "Panes, tabs, views"): FOLDERS with Home, the
 * favourites and This PC's drives. A click or Enter opens a folder in the source
 * pane; arrows move, Right opens a level and Left closes one, as in Explorer.
 */
export function Tree({
  home,
  activePath,
  follow,
  filterKey,
  favourites,
  onOpen,
  onClose,
}: TreeProps) {
  const [drives, setDrives] = useState<readonly DriveDto[]>([]);
  const [wsl, setWsl] = useState<readonly string[]>([]);
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(
    () => new Set(["pc"]),
  );
  const [collapsed, setCollapsed] = useState<ReadonlySet<string>>(
    () => new Set(),
  );
  const [children, setChildren] = useState<
    ReadonlyMap<string, readonly string[]>
  >(() => new Map());
  const [cursor, setCursor] = useState(0);
  const [scrollTop, setScrollTop] = useState(0);
  const [height, setHeight] = useState(0);
  const listRef = useRef<HTMLDivElement>(null);
  /** Folders being read now, so each is asked for once. */
  const loadingRef = useRef(new Set<string>());
  /** The filter the folders were read with; an answer read with another is dropped. */
  const filterRef = useRef(filterKey);
  /** Git states by place (lower-cased), for the folders read (DESIGN Part II). */
  const [badges, setBadges] = useState<ReadonlyMap<string, GitBadge>>(
    () => new Map(),
  );
  /** The folders read, for the git events, which read their badges again. */
  const childrenRef = useRef(children);

  useEffect(() => {
    childrenRef.current = children;
  }, [children]);

  // A repository's state moved: its folders that were read get their badges again.
  useEffect(() => {
    const stopping = events.gitChanged.listen((event) => {
      const { workTree } = event.payload;
      for (const [place, names] of childrenRef.current) {
        if (!isInside(place, workTree)) continue;
        void readBadges(place, names).then((states) => {
          if (states !== null) {
            setBadges((now) => withBadges(now, place, names, states));
          }
        });
      }
    });
    return () => {
      void stopping.then((stop) => stop());
    };
  }, []);

  useEffect(() => {
    void commands.drivesList().then((result) => {
      if (result.status === "ok") setDrives(result.data);
    });
  }, []);

  // WSL's distros (B-29), from the registry; `[tree] wsl` is part of the filter key.
  // biome-ignore lint/correctness/useExhaustiveDependencies: the filter key names what to read again
  useEffect(() => {
    void commands.wslDistrosList().then(setWsl);
  }, [filterKey]);

  // Hidden or system folders now show or hide: every folder is read again.
  useEffect(() => {
    if (filterRef.current === filterKey) return;
    filterRef.current = filterKey;
    loadingRef.current.clear();
    setChildren(new Map());
    setBadges(new Map());
  }, [filterKey]);

  // A new active folder lets follow open what the person closed before.
  useEffect(() => {
    if (activePath !== null) setCollapsed(new Set());
  }, [activePath]);

  useEffect(() => {
    const list = listRef.current;
    if (list === null) return;
    const observer = new ResizeObserver(() => setHeight(list.clientHeight));
    observer.observe(list);
    return () => observer.disconnect();
  }, []);

  const rows = treeModel({
    home,
    favourites,
    drives,
    wsl,
    activePath,
    follow,
    expanded,
    collapsed,
    children,
  });

  // Every open row whose folder hasn't been read yet is read now.
  useEffect(() => {
    for (const row of rows) {
      const place = row.place;
      // This PC's children are the drives, which come from drivesList.
      if (row.kind === "pc" || !row.isExpanded || place === null) continue;
      if (children.has(place)) continue;
      if (loadingRef.current.has(place)) continue;
      loadingRef.current.add(place);
      const filter = filterRef.current;
      void commands.treeChildren({ path: place }).then((result) => {
        if (filter !== filterRef.current) return;
        loadingRef.current.delete(place);
        // A folder that can't be read shows no subfolders, like an empty one.
        const names = result.status === "ok" ? result.data : [];
        setChildren((m) => new Map(m).set(place, names));
        void readBadges(place, names).then((states) => {
          if (states !== null && filter === filterRef.current) {
            setBadges((now) => withBadges(now, place, names, states));
          }
        });
      });
    }
  });

  const selectedIndex = rows.findIndex((r) => r.isSelected);
  // The followed folder sits a third of the way down, so its subfolders show below it,
  // and stays there while folders above it load; not while the keyboard is in the tree.
  useEffect(() => {
    const list = listRef.current;
    if (selectedIndex < 0 || list === null) return;
    if (list.contains(document.activeElement)) return;
    setCursor(selectedIndex);
    list.scrollTop = Math.max(
      0,
      selectedIndex * ROW_HEIGHT - Math.floor(list.clientHeight / 3),
    );
  }, [selectedIndex]);

  // The keyboard cursor stays in view as it moves.
  useEffect(() => {
    const list = listRef.current;
    if (list === null) return;
    const top = cursor * ROW_HEIGHT;
    if (top < list.scrollTop) list.scrollTop = top;
    else if (top + ROW_HEIGHT > list.scrollTop + list.clientHeight) {
      list.scrollTop = top + ROW_HEIGHT - list.clientHeight;
    }
  }, [cursor]);

  const toggle = (row: TreeNode) => {
    if (!row.canExpand) return;
    if (row.isExpanded) {
      setExpanded((s) => without(s, row.id));
      setCollapsed((s) => new Set(s).add(row.id));
      return;
    }
    setCollapsed((s) => without(s, row.id));
    setExpanded((s) => new Set(s).add(row.id));
    // Opening reads the folder again, so it shows what is there now.
    const place = row.place;
    if (place !== null) {
      setChildren((m) => {
        const next = new Map(m);
        next.delete(place);
        return next;
      });
    }
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    // Anything else, Alt+Enter included, goes on to the window's commands.
    if (!isTreeKey(e)) return;
    const row = rows[cursor];
    const last = rows.length - 1;
    const page = Math.max(1, Math.floor(height / ROW_HEIGHT) - 1);
    switch (e.key) {
      case "ArrowDown":
        setCursor(Math.min(last, cursor + 1));
        break;
      case "ArrowUp":
        setCursor(Math.max(0, cursor - 1));
        break;
      case "PageDown":
        setCursor(Math.min(last, cursor + page));
        break;
      case "PageUp":
        setCursor(Math.max(0, cursor - page));
        break;
      case "Home":
        setCursor(0);
        break;
      case "End":
        setCursor(last);
        break;
      case "ArrowRight":
        if (row?.canExpand && !row.isExpanded) toggle(row);
        else if (row?.isExpanded) setCursor(Math.min(last, cursor + 1));
        break;
      case "ArrowLeft": {
        if (row?.isExpanded) toggle(row);
        else if (parentOf(rows, cursor) >= 0) setCursor(parentOf(rows, cursor));
        break;
      }
      case "Enter":
        if (row?.place) onOpen(row.place);
        else if (row) toggle(row);
        break;
      default: {
        // A letter moves to the next row starting with it, as in Windows' trees.
        const isTyping =
          e.key.length === 1 && !e.ctrlKey && !e.altKey && !e.metaKey;
        if (!isTyping) return;
        const letter = e.key.toLowerCase();
        for (let step = 1; step <= rows.length; step++) {
          const at = (cursor + step) % rows.length;
          if (rows[at]?.label.toLowerCase().startsWith(letter)) {
            setCursor(at);
            break;
          }
        }
      }
    }
    // These keys are the tree's here, not the panes' cursor keys.
    e.preventDefault();
    e.stopPropagation();
  };

  const { first, count } = computeWindow(
    scrollTop,
    height,
    ROW_HEIGHT,
    rows.length,
    OVERSCAN,
  );

  return (
    <nav className="tree" aria-label="Folder tree" data-area="tree">
      <div className="tree-header">
        <span className="tree-title">FOLDERS</span>
        <button
          type="button"
          className="tree-close"
          aria-label="Hide the folder tree"
          title="Hide the folder tree (F9)"
          onClick={onClose}
        >
          ×
        </button>
      </div>
      <div
        ref={listRef}
        className="tree-list"
        role="tree"
        aria-label="Folders"
        tabIndex={0}
        aria-activedescendant={
          rows[cursor] === undefined ? undefined : `tree-row-${cursor}`
        }
        onKeyDown={onKeyDown}
        onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
      >
        <div
          className="tree-space"
          style={{ height: rows.length * ROW_HEIGHT }}
        >
          {rows.slice(first, first + count).map((row, k) => {
            const index = first + k;
            return (
              // biome-ignore lint/a11y/useKeyWithClickEvents: the tree takes the keys (Up, Down, Left, Right, Enter) and points at this row with aria-activedescendant.
              // biome-ignore lint/a11y/useFocusableInteractive: focus stays on the tree (aria-activedescendant).
              <div
                key={row.id}
                id={`tree-row-${index}`}
                role="treeitem"
                aria-label={spokenName(row)}
                aria-level={row.depth + 1}
                aria-expanded={row.canExpand ? row.isExpanded : undefined}
                aria-selected={row.isSelected}
                className="tree-row"
                data-cursor={index === cursor}
                style={{
                  top: index * ROW_HEIGHT,
                  paddingLeft: 6 + row.depth * 14,
                }}
                onClick={() => {
                  setCursor(index);
                  if (row.place !== null) onOpen(row.place);
                  else toggle(row);
                }}
              >
                {/* The pointer twin of Right and Left on this row; assistive tech has
                    aria-expanded and the keys. */}
                <span
                  className="tree-twisty"
                  data-open={row.isExpanded}
                  aria-hidden="true"
                  onClick={(e) => {
                    e.stopPropagation();
                    setCursor(index);
                    toggle(row);
                  }}
                >
                  {row.canExpand ? "›" : ""}
                </span>
                <span className="tree-label">{row.label}</span>
                {row.kind === "folder" && row.place !== null && (
                  <TreeBadge state={badges.get(row.place.toLowerCase())} />
                )}
                {row.drive !== undefined && row.drive.total > 0 && (
                  <span className="tree-free">
                    {formatSize(row.drive.free, 1024)} free
                  </span>
                )}
              </div>
            );
          })}
        </div>
      </div>
    </nav>
  );
}

/** A folder's git state after its name; nothing outside git. */
function TreeBadge({ state }: { state: GitBadge | undefined }) {
  return state === undefined ? null : <GitMark state={state} look="cell" />;
}
