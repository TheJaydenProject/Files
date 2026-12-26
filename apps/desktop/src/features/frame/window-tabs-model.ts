import type {
  WindowLayoutDto_Deserialize,
  WindowLayoutDto_Serialize,
} from "../../bindings";
import {
  defaultLayout,
  type Layout,
  layoutFromDto,
  layoutToDto,
} from "./layout-model";
import { newTab, nextTabKey, tabTitle } from "./tabs-model";

/** A window tab (DESIGN FR-2): a whole frame, its two panes and their tabs. */
export interface WindowTab {
  /** Names the window tab; never reused. */
  key: number;
  layout: Layout;
}

/** A window's tabs, in the titlebar; `active` is the one shown. */
export interface WindowTabs {
  tabs: WindowTab[];
  active: number;
}

export type WindowTabAction =
  /** After the shown one, and shown. */
  | { type: "insert"; tab: WindowTab }
  | { type: "close"; index: number }
  | { type: "closeOthers"; index: number }
  | { type: "activate"; index: number }
  | { type: "next" }
  | { type: "previous" }
  | { type: "move"; index: number; by: number }
  /** A drag: `to` counts places in the row as it was, before the tab left it. */
  | { type: "moveTo"; index: number; to: number }
  /** Gone to a new window; found by its key, as the row may have changed meanwhile. */
  | { type: "take"; key: number };

/**
 * Takes out the window tab at `index`: the shown one stays shown when it is another,
 * else its right neighbour is shown, else its left. A window keeps its last window tab.
 */
function removeAt(s: WindowTabs, index: number): WindowTabs {
  if (s.tabs[index] === undefined || s.tabs.length < 2) return s;
  const tabs = s.tabs.filter((_, i) => i !== index);
  const active =
    index < s.active
      ? s.active - 1
      : index === s.active
        ? Math.min(index, tabs.length - 1)
        : s.active;
  return { tabs, active };
}

/** Moves one window tab `by` places, stopping at neither end; the shown one stays shown. */
function moveBy(s: WindowTabs, index: number, by: number): WindowTabs {
  const to = index + by;
  const moving = s.tabs[index];
  if (moving === undefined || to < 0 || to >= s.tabs.length || to === index) {
    return s;
  }
  const tabs = [...s.tabs];
  tabs.splice(index, 1);
  tabs.splice(to, 0, moving);
  const shown = s.tabs[s.active];
  return { tabs, active: shown === undefined ? 0 : tabs.indexOf(shown) };
}

/** Returns the same object when nothing changes, so nothing re-renders or saves. */
export function windowTabsReducer(
  s: WindowTabs,
  a: WindowTabAction,
): WindowTabs {
  const count = s.tabs.length;
  switch (a.type) {
    case "insert": {
      const tabs = [...s.tabs];
      tabs.splice(s.active + 1, 0, a.tab);
      return { tabs, active: s.active + 1 };
    }
    case "close":
      return removeAt(s, a.index);
    case "closeOthers": {
      const kept = s.tabs[a.index];
      if (kept === undefined || count < 2) return s;
      return { tabs: [kept], active: 0 };
    }
    case "activate":
      if (a.index === s.active || s.tabs[a.index] === undefined) return s;
      return { ...s, active: a.index };
    case "next":
      return count < 2 ? s : { ...s, active: (s.active + 1) % count };
    case "previous":
      return count < 2 ? s : { ...s, active: (s.active - 1 + count) % count };
    case "move":
      return moveBy(s, a.index, a.by);
    case "moveTo": {
      const to = a.to > a.index ? a.to - 1 : a.to;
      return moveBy(s, a.index, to - a.index);
    }
    case "take":
      return removeAt(
        s,
        s.tabs.findIndex((t) => t.key === a.key),
      );
  }
}

/** Applies a frame change to window tab `key` only; the same object when nothing changes. */
export function changeLayout(
  s: WindowTabs,
  key: number,
  change: (l: Layout) => Layout,
): WindowTabs {
  const index = s.tabs.findIndex((t) => t.key === key);
  const tab = s.tabs[index];
  if (tab === undefined) return s;
  const layout = change(tab.layout);
  if (layout === tab.layout) return s;
  return {
    ...s,
    tabs: s.tabs.map((t, i) => (i === index ? { ...t, layout } : t)),
  };
}

/**
 * A window tab on the folders `from` shows, one tab in each pane, with its split and
 * tree: as a new tab copies only its folder (Ctrl+T), a new window tab copies only the
 * panes' folders.
 */
export function newWindowTab(
  from: Layout,
  key: () => number = nextTabKey,
): WindowTab {
  const tabKey = key();
  return {
    key: tabKey,
    layout: {
      home: from.home,
      frame: { ...from.frame },
      panes: from.panes.map((p) => ({
        tabs: [{ ...newTab(p.tabs[p.active]?.place ?? from.home), key: key() }],
        active: 0,
        closed: [],
      })),
    },
  };
}

/** What a window tab shows in the titlebar: its source pane's folder ("Downloads"). */
export function windowTabTitle(layout: Layout): string {
  const pane = layout.panes[layout.frame.source];
  const place = pane?.tabs[pane.active]?.place ?? layout.home;
  return tabTitle(place) || place;
}

/** What state.toml kept for this window, made safe to show: always one window tab. */
export function windowTabsFromDto(
  saved: WindowLayoutDto_Serialize,
  home: string,
): WindowTabs {
  const tabs = saved.tabs.map((t) => ({
    key: nextTabKey(),
    layout: layoutFromDto(t, home),
  }));
  if (tabs.length === 0) {
    return {
      tabs: [{ key: nextTabKey(), layout: defaultLayout(home) }],
      active: 0,
    };
  }
  const isActiveValid =
    Number.isInteger(saved.active) &&
    saved.active >= 0 &&
    saved.active < tabs.length;
  return { tabs, active: isActiveValid ? saved.active : 0 };
}

export function windowTabsToDto(s: WindowTabs): WindowLayoutDto_Deserialize {
  return { tabs: s.tabs.map((t) => layoutToDto(t.layout)), active: s.active };
}
