import type {
  LayoutDto_Deserialize,
  LayoutDto_Serialize,
  TabState_Serialize,
} from "../../bindings";

/** One tab as state.toml keeps it (DESIGN 8.3); hence the snake_case keys. */
export type TabLayout = TabState_Serialize;

export interface PaneLayout {
  tabs: TabLayout[];
  /** The tab shown, as an index into `tabs`. */
  active: number;
}

/** The window: two panes side by side; `source` is the one keys act on. */
export interface Layout {
  frame: { source: number; split: number };
  panes: PaneLayout[];
}

export type LayoutAction =
  | { type: "switchPane" }
  | { type: "focusPane"; pane: number }
  | { type: "split"; value: number }
  | { type: "place"; pane: number; place: string };

/** Neither pane ever gets narrower than this share of the window. */
export const SPLIT_MIN = 0.15;
export const SPLIT_MAX = 0.85;
const PANE_COUNT = 2;

export function newTab(place: string): TabLayout {
  return {
    place,
    view: "details",
    sort: "name",
    descending: false,
    folders_first: true,
    group: "none",
    zoom: 100,
    columns: ["name", "size", "type", "modified", "attr"],
  };
}

function paneAt(place: string): PaneLayout {
  return { tabs: [newTab(place)], active: 0 };
}

/** In range and rounded to a thousandth, so repeated steps don't gather float noise. */
export function clampSplit(value: number): number {
  if (!Number.isFinite(value)) return 0.5;
  const rounded = Math.round(value * 1000) / 1000;
  return Math.min(SPLIT_MAX, Math.max(SPLIT_MIN, rounded));
}

export function defaultLayout(home: string): Layout {
  return {
    frame: { source: 0, split: 0.5 },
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
    const tabs = (pane?.tab ?? []).map((t) =>
      t.place === "" ? { ...t, place: home } : t,
    );
    if (pane === undefined || tabs.length === 0) return paneAt(home);
    const isActiveValid =
      Number.isInteger(pane.active) &&
      pane.active >= 0 &&
      pane.active < tabs.length;
    return { tabs, active: isActiveValid ? pane.active : 0 };
  });
  const { source, split } = saved.frame;
  return {
    frame: {
      source: source === 1 ? 1 : 0,
      split: split === null ? 0.5 : clampSplit(split),
    },
    panes,
  };
}

export function layoutToDto(layout: Layout): LayoutDto_Deserialize {
  return {
    frame: layout.frame,
    panes: layout.panes.map((p) => ({ tab: p.tabs, active: p.active })),
  };
}

/** Returns the same layout when nothing changes, so nothing re-renders or saves. */
export function layoutReducer(s: Layout, a: LayoutAction): Layout {
  switch (a.type) {
    case "switchPane":
      return { ...s, frame: { ...s.frame, source: 1 - s.frame.source } };
    case "focusPane":
      if (a.pane === s.frame.source || s.panes[a.pane] === undefined) return s;
      return { ...s, frame: { ...s.frame, source: a.pane } };
    case "split": {
      const split = clampSplit(a.value);
      return split === s.frame.split
        ? s
        : { ...s, frame: { ...s.frame, split } };
    }
    case "place": {
      const pane = s.panes[a.pane];
      const tab = pane?.tabs[pane.active];
      if (pane === undefined || tab === undefined || tab.place === a.place) {
        return s;
      }
      const tabs = pane.tabs.map((t, i) =>
        i === pane.active ? { ...t, place: a.place } : t,
      );
      return {
        ...s,
        panes: s.panes.map((p, i) => (i === a.pane ? { ...p, tabs } : p)),
      };
    }
  }
}
