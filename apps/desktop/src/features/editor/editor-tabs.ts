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

/** `[[editor.tab]]`: the tabs with a file, each with its cursor; a new text isn't kept. */
export function keptTabs(
  tabs: readonly TabLike[],
): { path: string; cursor: number }[] {
  return tabs.flatMap((t) =>
    t.path === null ? [] : [{ path: t.path, cursor: t.cursor }],
  );
}
