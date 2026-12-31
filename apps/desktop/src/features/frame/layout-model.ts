import type {
  LayoutDto_Deserialize,
  LayoutDto_Serialize,
  SortSpec,
} from "../../bindings";
import {
  CLOSED_LIMIT,
  newTab,
  nextTabKey,
  type PaneTabs,
  type Tab,
  type TabAction,
  tabLayout,
  tabsReducer,
} from "./tabs-model";

export { newTab };
export type PaneLayout = PaneTabs;

/** The window: two panes side by side; `source` is the one keys act on. */
export interface Layout {
  /** Where a pane that loses its last tab opens. */
  home: string;
  /** `tree`: whether the folder tree is shown (F9). */
  frame: { source: number; split: number; tree: boolean };
  panes: PaneLayout[];
}

export type LayoutAction =
  | { type: "switchPane" }
  | { type: "toggleTree" }
  | { type: "focusPane"; pane: number }
  | { type: "split"; value: number }
  | { type: "place"; pane: number; place: string }
  /** A tab's folder changed, shown or not; found by its key. */
  | { type: "tabPlace"; key: number; place: string }
  /** The sort a tab's pane changed to, kept for the next start. */
  | { type: "tabSort"; key: number; sort: SortSpec }
  /** The zoom a tab's pane changed to, in percent. */
  | { type: "tabZoom"; key: number; zoom: number }
  /** A tab's view; it starts at 100% unless the tab keeps its zoom. */
  | { type: "tabView"; key: number; view: string }
  /** "Keep the pane's zoom" for a tab. */
  | { type: "tabKeepZoom"; key: number; on: boolean }
  /** The columns chosen for a tab (Part II's ids, "name" first). */
  | { type: "tabColumns"; key: number; columns: string[] }
  /** What a tab groups its rows by ("none" for no groups). */
  | { type: "tabGroup"; key: number; group: string }
  | { type: "tabs"; pane: number; action: TabAction }
  | { type: "swapPanes" }
  /**
   * To the other pane, after its shown tab or at `to`; `key` is for the Home tab if
   * the pane would be left empty.
   */
  | { type: "moveTab"; pane: number; index: number; key: number; to?: number };

/** Neither pane ever gets narrower than this share of the window. */
export const SPLIT_MIN = 0.15;
export const SPLIT_MAX = 0.85;
const PANE_COUNT = 2;

function paneAt(place: string): PaneLayout {
  return {
    tabs: [{ ...newTab(place), key: nextTabKey() }],
    active: 0,
    closed: [],
  };
}

/** In range and rounded to a thousandth, so repeated steps don't gather float noise. */
export function clampSplit(value: number): number {
  if (!Number.isFinite(value)) return 0.5;
  const rounded = Math.round(value * 1000) / 1000;
  return Math.min(SPLIT_MAX, Math.max(SPLIT_MIN, rounded));
}

export function defaultLayout(home: string): Layout {
  return {
    home,
    frame: { source: 0, split: 0.5, tree: true },
    panes: [paneAt(home), paneAt(home)],
  };
}

/**
 * What state.toml held, made safe to show: always two panes, each with a tab, and only
 * numbers in range. A pane or tab with nothing saved opens home.
 */
export function layoutFromDto(
  saved: LayoutDto_Serialize,
  home: string,
): Layout {
  const panes = Array.from({ length: PANE_COUNT }, (_, i): PaneLayout => {
    const pane = saved.panes[i];
    const tabs = (pane?.tab ?? []).map((t) => ({
      ...t,
      place: t.place === "" ? home : t.place,
      key: nextTabKey(),
    }));
    if (pane === undefined || tabs.length === 0) return paneAt(home);
    const isActiveValid =
      Number.isInteger(pane.active) &&
      pane.active >= 0 &&
      pane.active < tabs.length;
    return { tabs, active: isActiveValid ? pane.active : 0, closed: [] };
  });
  const { source, split, tree } = saved.frame;
  return {
    home,
    frame: {
      source: source === 1 ? 1 : 0,
      split: split === null ? 0.5 : clampSplit(split),
      tree,
    },
    panes,
  };
}

/**
 * `next` with each pane's closed tabs kept from `before`, and the tabs `next` replaced
 * added to them, so Ctrl+Shift+T brings those back (13A fix X29).
 */
export function keepClosedTabs(before: Layout, next: Layout): Layout {
  return {
    ...next,
    panes: next.panes.map((pane, i) => {
      const old = before.panes[i];
      if (old === undefined) return pane;
      const replaced = old.tabs.map((tab, index) => ({
        tab: tabLayout(tab),
        index,
      }));
      return {
        ...pane,
        closed: [...old.closed, ...replaced].slice(-CLOSED_LIMIT),
      };
    }),
  };
}

export function layoutToDto(layout: Layout): LayoutDto_Deserialize {
  return {
    frame: layout.frame,
    panes: layout.panes.map((p) => ({
      tab: p.tabs.map(tabLayout),
      active: p.active,
    })),
  };
}

function withPane(s: Layout, index: number, pane: PaneLayout): Layout {
  if (s.panes[index] === pane) return s;
  return { ...s, panes: s.panes.map((p, i) => (i === index ? pane : p)) };
}

/** Returns the same layout when nothing changes, so nothing re-renders or saves. */
/** The layout with tab `key` changed by `change`, wherever it is; as it was when no pane has it. */
function withTab(s: Layout, key: number, change: (t: Tab) => Tab): Layout {
  for (const [paneIndex, pane] of s.panes.entries()) {
    if (!pane.tabs.some((t) => t.key === key)) continue;
    const tabs = pane.tabs.map((t) => (t.key === key ? change(t) : t));
    return withPane(s, paneIndex, { ...pane, tabs });
  }
  return s;
}

export function layoutReducer(s: Layout, a: LayoutAction): Layout {
  switch (a.type) {
    case "switchPane":
      return { ...s, frame: { ...s.frame, source: 1 - s.frame.source } };
    case "toggleTree":
      return { ...s, frame: { ...s.frame, tree: !s.frame.tree } };
    case "focusPane":
      if (a.pane === s.frame.source || s.panes[a.pane] === undefined) return s;
      return { ...s, frame: { ...s.frame, source: a.pane } };
    case "split": {
      const split = clampSplit(a.value);
      return split === s.frame.split
        ? s
        : { ...s, frame: { ...s.frame, split } };
    }
    case "place":
      return layoutReducer(s, {
        type: "tabs",
        pane: a.pane,
        action: { type: "place", place: a.place },
      });
    case "tabPlace": {
      for (const [paneIndex, pane] of s.panes.entries()) {
        const tab = pane.tabs.find((t) => t.key === a.key);
        if (tab === undefined) continue;
        if (tab.place === a.place) return s;
        const tabs = pane.tabs.map((t) =>
          t.key === a.key ? { ...t, place: a.place } : t,
        );
        return withPane(s, paneIndex, { ...pane, tabs });
      }
      return s;
    }
    case "tabZoom": {
      for (const [paneIndex, pane] of s.panes.entries()) {
        if (!pane.tabs.some((t) => t.key === a.key)) continue;
        const tabs = pane.tabs.map((t) =>
          t.key === a.key ? { ...t, zoom: a.zoom } : t,
        );
        return withPane(s, paneIndex, { ...pane, tabs });
      }
      return s;
    }
    case "tabView":
      return withTab(s, a.key, (t) => ({
        ...t,
        view: a.view,
        zoom: t.keep_zoom ? t.zoom : 100,
      }));
    case "tabKeepZoom":
      return withTab(s, a.key, (t) => ({ ...t, keep_zoom: a.on }));
    case "tabColumns":
      return withTab(s, a.key, (t) => ({ ...t, columns: a.columns }));
    case "tabGroup":
      return withTab(s, a.key, (t) => ({ ...t, group: a.group }));
    case "tabSort": {
      const { field, descending, foldersFirst } = a.sort;
      for (const [paneIndex, pane] of s.panes.entries()) {
        if (!pane.tabs.some((t) => t.key === a.key)) continue;
        const tabs = pane.tabs.map((t) =>
          t.key === a.key
            ? { ...t, sort: field, descending, folders_first: foldersFirst }
            : t,
        );
        return withPane(s, paneIndex, { ...pane, tabs });
      }
      return s;
    }
    case "tabs": {
      const pane = s.panes[a.pane];
      if (pane === undefined) return s;
      return withPane(s, a.pane, tabsReducer(pane, a.action, s.home));
    }
    case "swapPanes": {
      const [left, right] = s.panes;
      if (left === undefined || right === undefined) return s;
      // The source pane's tabs move across, and keys follow them.
      return {
        ...s,
        frame: { ...s.frame, source: 1 - s.frame.source },
        panes: [right, left],
      };
    }
    case "moveTab": {
      const from = s.panes[a.pane];
      const to = s.panes[1 - a.pane];
      const tab = from?.tabs[a.index];
      if (from === undefined || to === undefined || tab === undefined) return s;
      const taken = tabsReducer(
        from,
        { type: "take", index: a.index, key: a.key },
        s.home,
      );
      const arrived = tabsReducer(
        to,
        { type: "insert", tab, at: a.to },
        s.home,
      );
      return withPane(withPane(s, a.pane, taken), 1 - a.pane, arrived);
    }
  }
}
