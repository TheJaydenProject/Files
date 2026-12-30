import type { TabState_Serialize } from "../../bindings";
import { archiveParts } from "../archive/archive-model";
import {
  BIN_ADDRESS,
  BOOKS_ADDRESS,
  CAPTURES_ADDRESS,
  PC_ADDRESS,
} from "../panes/crumbs";

/** One tab as state.toml keeps it (DESIGN 8.3); hence the snake_case keys. */
export type TabLayout = TabState_Serialize;

/** A tab as the UI holds it: what state.toml keeps, plus the key naming its listing. */
export interface Tab extends TabLayout {
  key: number;
}

export interface ClosedTab {
  tab: TabLayout;
  /** Where it stood, so reopening puts it back there. */
  index: number;
}

export interface PaneTabs {
  tabs: Tab[];
  /** The tab shown, as an index into `tabs`. */
  active: number;
  /** What `Ctrl+Shift+T` reopens, the next one last. Not saved. */
  closed: ClosedTab[];
}

/** How many closed tabs a pane remembers. */
export const CLOSED_LIMIT = 20;

/**
 * Tab changes (DESIGN Part II, "Main window: tabs, panes, views, zoom"). Every action
 * that makes a tab carries the key for it, so the reducer stays pure.
 */
export type TabAction =
  | { type: "new"; key: number }
  | { type: "duplicate"; index: number; key: number }
  /** `key` is for the Home tab that replaces the last one. */
  | { type: "close"; index: number; key: number }
  | { type: "closeOthers"; index: number }
  | { type: "closeRight"; index: number }
  | { type: "closeAll"; key: number }
  | { type: "reopen"; key: number }
  | { type: "activate"; index: number }
  | { type: "next" }
  | { type: "previous" }
  /** `Ctrl+1` to `Ctrl+9`; 9 is the last tab. */
  | { type: "jump"; n: number }
  | { type: "move"; index: number; by: number }
  /** A drag: `to` counts places in the row as it was, before the tab left it. */
  | { type: "moveTo"; index: number; to: number }
  | { type: "place"; place: string }
  /** A tab arriving from the other pane; after the shown tab unless `at` says where. */
  | { type: "insert"; tab: Tab; at?: number }
  /** A tab leaving for the other pane: not remembered as closed. */
  | { type: "take"; index: number; key: number };

let lastKey = 0;

/** A key no tab has had, so a closed tab's listing is never mistaken for a new one. */
export function nextTabKey(): number {
  lastKey += 1;
  return lastKey;
}

export function newTab(place: string): TabLayout {
  return {
    place,
    view: "details",
    sort: "name",
    descending: false,
    folders_first: true,
    group: "none",
    zoom: 100,
    keep_zoom: false,
    // Attr is off by default (the owner's choice); the Columns menu adds it.
    columns: ["name", "size", "type", "modified"],
  };
}

/** What a tab shows: the last part of its folder ("Downloads"; a drive root is "C:"). */
export function tabTitle(place: string): string {
  if (place === PC_ADDRESS) return "This PC";
  if (place === BIN_ADDRESS) return "Recycle Bin";
  if (place === CAPTURES_ADDRESS) return "Captures";
  if (place === BOOKS_ADDRESS) return "Books";
  // Inside an archive: its folder, or at its top the archive itself.
  const archive = archiveParts(place);
  if (archive !== null) {
    return archive.inner === ""
      ? tabTitle(archive.file)
      : tabTitle(archive.inner);
  }
  const trimmed = place.replace(/\\+$/, "");
  return trimmed.slice(trimmed.lastIndexOf("\\") + 1);
}

/** What state.toml keeps of a tab. */
export function tabLayout({ key: _key, ...layout }: Tab): TabLayout {
  return layout;
}

function insertAt(p: PaneTabs, index: number, tab: Tab): PaneTabs {
  const tabs = [...p.tabs];
  tabs.splice(index, 0, tab);
  return { ...p, tabs, active: index };
}

/**
 * Removes the tabs at `remove`. The shown tab stays shown when it is kept; otherwise its
 * right neighbour is shown, else its left one. A pane is never empty: Home opens
 * when the last tab goes. Several closed at once are remembered so that reopening
 * them one by one rebuilds the row from the left.
 */
function removeTabs(
  p: PaneTabs,
  remove: ReadonlySet<number>,
  home: string,
  homeKey: number,
  isRemembered: boolean,
): PaneTabs {
  const kept = p.tabs.flatMap((tab, index) =>
    remove.has(index) ? [] : [{ tab, index }],
  );
  if (kept.length === p.tabs.length) return p;
  const gone = p.tabs.flatMap((tab, index) =>
    remove.has(index) ? [{ tab: tabLayout(tab), index }] : [],
  );
  const closed = isRemembered
    ? [...p.closed, ...gone.reverse()].slice(-CLOSED_LIMIT)
    : p.closed;
  if (kept.length === 0) {
    return { tabs: [{ ...newTab(home), key: homeKey }], active: 0, closed };
  }
  const stays = kept.findIndex((k) => k.index === p.active);
  const right = kept.findIndex((k) => k.index > p.active);
  const active = stays >= 0 ? stays : right >= 0 ? right : kept.length - 1;
  return { tabs: kept.map((k) => k.tab), active, closed };
}

/** Moves one tab `by` places, stopping at neither end; the shown tab stays shown. */
function moveBy(p: PaneTabs, index: number, by: number): PaneTabs {
  const to = index + by;
  const moving = p.tabs[index];
  if (moving === undefined || to < 0 || to >= p.tabs.length || to === index) {
    return p;
  }
  const tabs = [...p.tabs];
  tabs.splice(index, 1);
  tabs.splice(to, 0, moving);
  const active =
    p.active === index
      ? to
      : p.active > index && p.active <= to
        ? p.active - 1
        : p.active < index && p.active >= to
          ? p.active + 1
          : p.active;
  return { ...p, tabs, active };
}

const indexesWhere = (p: PaneTabs, keep: (index: number) => boolean) =>
  new Set(p.tabs.flatMap((_, i) => (keep(i) ? [i] : [])));

/** Returns the same object when nothing changes. */
export function tabsReducer(p: PaneTabs, a: TabAction, home: string): PaneTabs {
  const count = p.tabs.length;
  switch (a.type) {
    case "new": {
      const place = p.tabs[p.active]?.place ?? home;
      return insertAt(p, p.active + 1, { ...newTab(place), key: a.key });
    }
    case "duplicate": {
      const source = p.tabs[a.index];
      if (source === undefined) return p;
      return insertAt(p, a.index + 1, { ...tabLayout(source), key: a.key });
    }
    case "close":
      return removeTabs(p, new Set([a.index]), home, a.key, true);
    case "closeOthers":
      if (p.tabs[a.index] === undefined) return p;
      return removeTabs(
        p,
        indexesWhere(p, (i) => i !== a.index),
        home,
        0,
        true,
      );
    case "closeRight":
      return removeTabs(
        p,
        indexesWhere(p, (i) => i > a.index),
        home,
        0,
        true,
      );
    case "closeAll":
      return removeTabs(
        p,
        indexesWhere(p, () => true),
        home,
        a.key,
        true,
      );
    case "reopen": {
      const last = p.closed.at(-1);
      if (last === undefined) return p;
      const index = Math.min(last.index, count);
      const reopened = insertAt(p, index, { ...last.tab, key: a.key });
      return { ...reopened, closed: p.closed.slice(0, -1) };
    }
    case "activate":
      if (a.index === p.active || p.tabs[a.index] === undefined) return p;
      return { ...p, active: a.index };
    case "next":
      return count < 2 ? p : { ...p, active: (p.active + 1) % count };
    case "previous":
      return count < 2 ? p : { ...p, active: (p.active - 1 + count) % count };
    case "jump": {
      const index = a.n === 9 ? count - 1 : a.n - 1;
      if (index < 0 || index >= count || index === p.active) return p;
      return { ...p, active: index };
    }
    case "move":
      return moveBy(p, a.index, a.by);
    case "moveTo": {
      const to = a.to > a.index ? a.to - 1 : a.to;
      return moveBy(p, a.index, to - a.index);
    }
    case "place": {
      const tab = p.tabs[p.active];
      if (tab === undefined || tab.place === a.place) return p;
      const tabs = p.tabs.map((t, i) =>
        i === p.active ? { ...t, place: a.place } : t,
      );
      return { ...p, tabs };
    }
    case "insert": {
      const at = Math.min(Math.max(a.at ?? p.active + 1, 0), count);
      return insertAt(p, at, a.tab);
    }
    case "take":
      return removeTabs(p, new Set([a.index]), home, a.key, false);
  }
}
