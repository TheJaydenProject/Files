// The editor window's tabs (DESIGN FR-14, Part II "Text editor window"): one window,
// many files, kept for next launch as `[[editor.tab]] path, cursor`.

/** What the tab rules need of a tab: its file (null for a new text) and its state. */
export interface TabLike {
  path: string | null;
  isChanged: boolean;
  cursor: number;
}

/** Which tabs a close takes: the one, all but it, those to its right, or every tab. */
export type CloseWhich = "this" | "others" | "right" | "all";

/** The tab already holding `path` (Windows paths match whatever their case), or -1. */
export function tabFor(tabs: readonly TabLike[], path: string): number {
  const wanted = path.toLowerCase();
  return tabs.findIndex((t) => t.path?.toLowerCase() === wanted);
}

/** Whether the tab at `at` goes when `which` is closed from the tab at `active`. */
function isClosing(at: number, active: number, which: CloseWhich): boolean {
  switch (which) {
    case "this":
      return at === active;
    case "others":
      return at !== active;
    case "right":
      return at > active;
    case "all":
      return true;
  }
}

/**
 * The tabs left after a close, and which shows: the closed tab's right neighbour, the
 * left one when it was last, -1 when none is left.
 */
export function closeTabs<T extends TabLike>(
  tabs: readonly T[],
  active: number,
  which: CloseWhich,
): { tabs: T[]; active: number } {
  const left = tabs.filter((_, at) => !isClosing(at, active, which));
  if (left.length === 0) return { tabs: left, active: -1 };
  if (which !== "this") {
    return { tabs: left, active: left.indexOf(tabs[active] as T) };
  }
  return { tabs: left, active: Math.min(active, left.length - 1) };
}

/** Ctrl+Tab and Ctrl+Shift+Tab: the next or previous tab, round from the last to the first. */
export function stepTab(active: number, count: number, step: 1 | -1): number {
  if (count === 0) return -1;
  return (active + step + count) % count;
}

/** The tabs a close would take that hold unsaved changes: asked about first. */
export function unsavedAmong(
  tabs: readonly TabLike[],
  active: number,
  which: CloseWhich,
): number[] {
  return tabs.flatMap((t, at) =>
    t.isChanged && isClosing(at, active, which) ? [at] : [],
  );
}

/** What state.toml's `[editor]` keeps of the window for next launch. */
export interface KeptSession {
  tree: boolean;
  tree_width: number;
  tab: { path: string; cursor: number }[];
}

export interface Timers {
  set(run: () => void, ms: number): number;
  clear(id: number): void;
}

/** A tab opened or closed, or the folder pane changed: written soon. */
const KEEP_SOON_MS = 800;
/** Only cursors moved: written once they've rested a while. */
const KEEP_LATER_MS = 5000;

/** Whether two sessions differ in more than their cursors. */
const isOtherShape = (a: KeptSession, b: KeptSession) =>
  a.tree !== b.tree ||
  a.tree_width !== b.tree_width ||
  a.tab.length !== b.tab.length ||
  a.tab.some((t, i) => t.path !== b.tab[i]?.path);

/**
 * Writes the kept session as it changes, coalesced: nothing while the tabs of last
 * time are still opening (the window's list is incomplete then, and an empty one
 * would forget them), a cursor move after a rest, the latest only.
 * SIMPLIFICATION: a window that goes without flush() loses at most the cursor moves
 * of its last few seconds.
 */
export function sessionKeeper(
  write: (kept: KeptSession) => void,
  timers: Timers,
): { change(kept: KeptSession): void; restored(): void; flush(): void } {
  let isRestored = false;
  let latest: KeptSession | null = null;
  let written: KeptSession | null = null;
  let timer: number | null = null;
  const isWritten = () =>
    latest === null ||
    (written !== null && JSON.stringify(latest) === JSON.stringify(written));
  const writeNow = () => {
    if (timer !== null) timers.clear(timer);
    timer = null;
    if (latest === null || isWritten()) return;
    written = latest;
    write(latest);
  };
  const schedule = () => {
    if (timer !== null) timers.clear(timer);
    timer = null;
    if (!isRestored || latest === null || isWritten()) return;
    const isSoon = written === null || isOtherShape(latest, written);
    timer = timers.set(writeNow, isSoon ? KEEP_SOON_MS : KEEP_LATER_MS);
  };
  return {
    change: (kept) => {
      latest = kept;
      schedule();
    },
    restored: () => {
      isRestored = true;
      schedule();
    },
    flush: () => {
      if (isRestored) writeNow();
    },
  };
}

/** `[[editor.tab]]`: the tabs with a file, each with its cursor; a new text isn't kept. */
export function keptTabs(
  tabs: readonly TabLike[],
): { path: string; cursor: number }[] {
  return tabs.flatMap((t) =>
    t.path === null ? [] : [{ path: t.path, cursor: t.cursor }],
  );
}
