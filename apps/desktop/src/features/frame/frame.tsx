import {
  type KeyboardEvent,
  type PointerEvent,
  useEffect,
  useRef,
  useState,
} from "react";
import type { Favourite } from "../../bindings";
import { commands } from "../../bindings";
import {
  SPLIT_STEP,
  type TabCommand,
  type TabTarget,
} from "../../commands/frame-commands";
import { openMenu } from "../../menu";
import { paneOfTab } from "../panes/active-pane";
import { groupOf } from "../panes/group-of";
import { Pane } from "../panes/pane";
import { viewOf } from "../panes/views/views";
import { Tree } from "../tree/tree";
import { setFrameControls } from "./active-frame";
import {
  clampSplit,
  keepClosedTabs,
  type Layout,
  type LayoutAction,
  layoutFromDto,
  layoutReducer,
  layoutToDto,
  SPLIT_MAX,
  SPLIT_MIN,
} from "./layout-model";
import type { Point } from "./tab-drag";
import { TabStrip } from "./tab-strip";
import { newTab, nextTabKey, type TabAction, tabLayout } from "./tabs-model";
import "./frame.css";

type Update = (change: (l: Layout) => Layout) => void;

/**
 * Puts the cursor on `name` in the tab with `key` once its pane has mounted (a tab
 * `--select` opened a moment ago).
 * SIMPLIFICATION: waits a frame at a time, for about two seconds; a pane mounting later
 * than that opens with the cursor on its first row. Upgrade path: a cursor name kept
 * with the tab's layout, read by the pane's first listing.
 */
function showOnceMounted(key: number, folder: string, name: string): void {
  let frames = 120;
  const look = () => {
    const pane = paneOfTab(key);
    if (pane !== undefined) pane.showFile(folder, name);
    else if (--frames > 0) requestAnimationFrame(look);
  };
  requestAnimationFrame(look);
}

/**
 * Opens a tab in a new window (DESIGN B-13), under `screen` when it was dragged there,
 * and takes it out of this window only once the new one is open. It keeps its view and
 * sort there, in the left pane; the right pane opens at home.
 */
async function openTabInNewWindow(
  layout: Layout | null,
  target: TabTarget,
  screen: Point | undefined,
  update: Update,
): Promise<void> {
  const tab = layout?.panes[target.pane]?.tabs[target.index];
  if (tab === undefined) return;
  const physical = (v: number) => Math.round(v * window.devicePixelRatio);
  const result = await commands.windowNewWithTab({
    layout: {
      frame: { source: 0, split: 0.5, tree: true },
      panes: [
        { tab: [tabLayout(tab)], active: 0 },
        { tab: [], active: 0 },
      ],
    },
    x: screen === undefined ? null : physical(screen.x),
    y: screen === undefined ? null : physical(screen.y),
  });
  if (result.status === "error") {
    console.error(
      `The tab didn't open in a new window: ${result.error.message}`,
    );
    return;
  }
  const key = nextTabKey();
  // Found again by its key: the row may have changed while the window opened.
  update((l) => {
    const pane = l.panes.findIndex((p) =>
      p.tabs.some((t) => t.key === tab.key),
    );
    const index = l.panes[pane]?.tabs.findIndex((t) => t.key === tab.key) ?? -1;
    if (index < 0) return l;
    return layoutReducer(l, {
      type: "tabs",
      pane,
      action: { type: "take", index, key },
    });
  });
}

/** The grid columns of the left and right pane; the splitter sits in column 2. */
const COLUMNS = [1, 3];

/** The source pane's shown tab, if it has one. */
function sourceTabKey(l: Layout): number | undefined {
  const pane = l.panes[l.frame.source];
  return pane?.tabs[pane.active]?.key;
}

/** The area holding the keyboard focus: "tree", "pane-0" or "pane-1". */
function focusedArea(): string | undefined {
  return document.activeElement?.closest<HTMLElement>("[data-area]")?.dataset
    .area;
}

function shownKeys(layout: Layout): number[] {
  return layout.panes.flatMap((p) => {
    const tab = p.tabs[p.active];
    return tab === undefined ? [] : [tab.key];
  });
}

/** What a tab command does to the layout; `key` is for any tab it makes. */
function tabChange(
  command: TabCommand,
  { pane, index }: TabTarget,
  key: number,
): LayoutAction {
  const tabs = (action: TabAction): LayoutAction => ({
    type: "tabs",
    pane,
    action,
  });
  switch (command) {
    case "new":
      return tabs({ type: "new", key });
    case "close":
      return tabs({ type: "close", index, key });
    case "closeOthers":
      return tabs({ type: "closeOthers", index });
    case "closeRight":
      return tabs({ type: "closeRight", index });
    case "closeAll":
      return tabs({ type: "closeAll", key });
    case "reopen":
      return tabs({ type: "reopen", key });
    case "next":
      return tabs({ type: "next" });
    case "previous":
      return tabs({ type: "previous" });
    case "duplicate":
      return tabs({ type: "duplicate", index, key });
    case "moveLeft":
      return tabs({ type: "move", index, by: -1 });
    case "moveRight":
      return tabs({ type: "move", index, by: 1 });
    case "moveToOtherPane":
      return { type: "moveTab", pane, index, key };
    case "moveToNewWindow":
      // Asynchronous: openTabInNewWindow makes the change once the window is open.
      return { type: "tabs", pane, action: { type: "activate", index } };
  }
}

/**
 * One window tab: the folder tree, the two panes, their tabs and the split (DESIGN Part
 * II, "Panes, tabs, views"). Every mounted tab's pane is one child of the grid, placed in
 * its pane's column, so swapping the panes or moving a tab across keeps its listing and
 * history. A window tab that isn't shown stays mounted but hidden, so its panes keep
 * their folders, cursors and live listings. `treeFollows` is `[tree] follow`;
 * `treeFilter` names what `[folders]` and `[git]` show, so the tree reads its folders
 * and their git badges again when that changes.
 */
export function Frame({
  layout,
  onChange,
  isShown,
  home,
  favourites,
  treeFollows,
  treeFilter,
}: {
  layout: Layout;
  /** Changes this window tab's layout; the window keeps it with its other tabs. */
  onChange(change: (l: Layout) => Layout): void;
  /** Whether this is the window tab shown; only that one gets the keys. */
  isShown: boolean;
  home: string;
  /** `[[favourite]]`, shown in the tree. */
  favourites: readonly Favourite[];
  treeFollows: boolean;
  treeFilter: string;
}) {
  /** Tabs shown at least once: only these have a pane, so only these read a folder. */
  const [mountedKeys, setMountedKeys] = useState<ReadonlySet<number>>(
    () => new Set(),
  );
  /** The split while it is dragged; the layout (and state.toml) gets it on release. */
  const [dragSplit, setDragSplit] = useState<number | null>(null);
  /** The same, set at once: the release can arrive before the last move has rendered. */
  const dragRef = useRef<number | null>(null);
  const frameRef = useRef<HTMLDivElement>(null);
  const rowRef = useRef<HTMLDivElement>(null);
  /** The latest layout, for commands that only read it. */
  const layoutRef = useRef<Layout>(layout);
  /** The latest onChange, for the commands registered once below. */
  const onChangeRef = useRef(onChange);
  const update: Update = (change) => onChangeRef.current(change);

  const dispatch = (action: LayoutAction) =>
    update((l) => layoutReducer(l, action));

  useEffect(() => {
    layoutRef.current = layout;
    onChangeRef.current = onChange;
  });

  // A shown tab gets a pane for good; a tab that left the window stops its listing.
  useEffect(() => {
    const live = new Set(layout.panes.flatMap((p) => p.tabs.map((t) => t.key)));
    const gone = [...mountedKeys].filter((k) => !live.has(k));
    const added = shownKeys(layout).filter((k) => !mountedKeys.has(k));
    if (gone.length === 0 && added.length === 0) return;
    for (const tab of gone) void commands.listingClose({ tab });
    setMountedKeys(
      new Set([...[...mountedKeys].filter((k) => live.has(k)), ...added]),
    );
  }, [layout, mountedKeys]);

  // Only the window tab shown answers the frame's keys. React runs every cleanup before
  // any setup, so switching window tabs never leaves the old one's controls set.
  useEffect(() => {
    if (!isShown) return;
    const update: Update = (change) => onChangeRef.current(change);
    const sourceTab = (l: Layout): TabTarget => ({
      pane: l.frame.source,
      index: l.panes[l.frame.source]?.active ?? 0,
    });
    setFrameControls({
      switchPane: () => update((l) => layoutReducer(l, { type: "switchPane" })),
      moveSplit: (by) =>
        update((l) =>
          layoutReducer(l, { type: "split", value: l.frame.split + by }),
        ),
      resetSplit: () =>
        update((l) => layoutReducer(l, { type: "split", value: 0.5 })),
      tabs: (command, target) => {
        if (command === "moveToNewWindow") {
          const l = layoutRef.current;
          void openTabInNewWindow(l, target ?? sourceTab(l), undefined, update);
          return;
        }
        const key = nextTabKey();
        update((l) =>
          layoutReducer(l, tabChange(command, target ?? sourceTab(l), key)),
        );
      },
      tabPlace: (target) => {
        const l = layoutRef.current;
        const { pane, index } = target ?? sourceTab(l);
        return l.panes[pane]?.tabs[index]?.place ?? null;
      },
      otherPlace: () => {
        const l = layoutRef.current;
        const other = l.panes[1 - l.frame.source];
        return other?.tabs[other.active]?.place ?? null;
      },
      panePlaces: () => {
        const l = layoutRef.current;
        const shown = (pane: number) => {
          const p = l.panes[pane];
          return p?.tabs[p.active]?.place ?? null;
        };
        return { left: shown(0), right: shown(1) };
      },
      jumpToTab: (n) =>
        update((l) =>
          layoutReducer(l, {
            type: "tabs",
            pane: l.frame.source,
            action: { type: "jump", n },
          }),
        ),
      canReopenTab: () => {
        const l = layoutRef.current;
        return (l.panes[l.frame.source]?.closed.length ?? 0) > 0;
      },
      swapPanes: () => update((l) => layoutReducer(l, { type: "swapPanes" })),
      showFolderIn: (where) => {
        const l = layoutRef.current;
        const source = l.frame.source;
        const target =
          where === "other" ? 1 - source : where === "left" ? 0 : 1;
        const from = l.panes[source];
        const to = l.panes[target];
        if (target === source || from === undefined || to === undefined) return;
        const place = from.tabs[from.active]?.place;
        const shown = to.tabs[to.active];
        if (place === undefined || shown === undefined) return;
        paneOfTab(shown.key)?.openPlace(place);
      },
      toggleTree: () => {
        const l = layoutRef.current;
        // Hiding the tree that holds the focus hands it to the source pane.
        if (l.frame.tree && focusedArea() === "tree") {
          const key = sourceTabKey(l);
          if (key !== undefined) paneOfTab(key)?.focusList();
        }
        update((x) => layoutReducer(x, { type: "toggleTree" }));
      },
      moveArea: (by) => {
        const l = layoutRef.current;
        const areas = [...(l.frame.tree ? ["tree"] : []), "pane-0", "pane-1"];
        const here = areas.indexOf(focusedArea() ?? `pane-${l.frame.source}`);
        const next = areas[(here + by + areas.length) % areas.length];
        if (next === "tree") {
          rowRef.current?.querySelector<HTMLElement>("[role=tree]")?.focus();
          return;
        }
        const pane = next === "pane-0" ? 0 : 1;
        update((x) => layoutReducer(x, { type: "focusPane", pane }));
        const shown = l.panes[pane]?.tabs[l.panes[pane]?.active ?? 0];
        if (shown !== undefined) paneOfTab(shown.key)?.focusList();
      },
      showFileInOtherPane: (folder, name) => {
        const l = layoutRef.current;
        const other = l.panes[1 - l.frame.source];
        const shown = other?.tabs[other.active];
        if (shown !== undefined) paneOfTab(shown.key)?.showFile(folder, name);
      },
      openTabAt: (folder, name) => {
        const source = layoutRef.current.frame.source;
        const key = nextTabKey();
        // Beside the source pane's shown tab, and shown, as Ctrl+T opens a tab.
        update((l) => {
          const pane = l.panes[source];
          if (pane === undefined) return l;
          return layoutReducer(l, {
            type: "tabs",
            pane: source,
            action: {
              type: "insert",
              tab: { ...newTab(folder), key },
              at: pane.active + 1,
            },
          });
        });
        if (name !== null) showOnceMounted(key, folder, name);
      },
      currentLayout: () => layoutToDto(layoutRef.current),
      // The tabs that go stop their listings (the effect above); the new ones list. The
      // tabs replaced join each pane's closed tabs, for Ctrl+Shift+T (X29).
      restoreLayout: (saved) =>
        update((l) => keepClosedTabs(l, layoutFromDto(saved, l.home))),
      openPlace: (place, fromTab, where) => {
        const holds = (p: Layout["panes"][number]) =>
          p.tabs.some((t) => t.key === fromTab);
        if (where === "otherPane") {
          const l = layoutRef.current;
          const pane = l.panes.findIndex(holds);
          const other = l.panes[1 - pane];
          const shown = other?.tabs[other.active];
          if (pane >= 0 && shown !== undefined) {
            paneOfTab(shown.key)?.openPlace(place);
          }
          return;
        }
        // Beside the crumb's tab, and shown, as Ctrl+T opens a tab.
        const key = nextTabKey();
        update((l) => {
          const pane = l.panes.findIndex(holds);
          const index =
            l.panes[pane]?.tabs.findIndex((t) => t.key === fromTab) ?? -1;
          if (index < 0) return l;
          return layoutReducer(l, {
            type: "tabs",
            pane,
            action: {
              type: "insert",
              tab: { ...newTab(place), key },
              at: index + 1,
            },
          });
        });
      },
    });
    return () => setFrameControls(null);
  }, [isShown]);

  const split = dragSplit ?? layout.frame.split;

  const splitAt = (clientX: number): number => {
    const rect = frameRef.current?.getBoundingClientRect();
    if (rect === undefined || rect.width === 0) return split;
    return clampSplit((clientX - rect.left) / rect.width);
  };

  const drag = (value: number | null) => {
    dragRef.current = value;
    setDragSplit(value);
  };

  const onSplitterPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    // Keeps the keyboard focus in the pane: no mousedown follows, so nothing refocuses.
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    drag(splitAt(e.clientX));
  };

  const onSplitterKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const next =
      e.key === "ArrowLeft"
        ? split - SPLIT_STEP
        : e.key === "ArrowRight"
          ? split + SPLIT_STEP
          : e.key === "Home"
            ? SPLIT_MIN
            : e.key === "End"
              ? SPLIT_MAX
              : null;
    if (next === null) return;
    // The window's key handler would take Home and End as cursor keys.
    e.preventDefault();
    e.stopPropagation();
    dispatch({ type: "split", value: next });
  };

  const mounted = layout.panes.flatMap((pane, paneIndex) =>
    pane.tabs.flatMap((tab, index) => {
      const isTabShown = index === pane.active;
      return isTabShown || mountedKeys.has(tab.key)
        ? [{ tab, paneIndex, isTabShown }]
        : [];
    }),
  );

  const source = layout.panes[layout.frame.source];
  const sourceTab = source?.tabs[source.active];

  return (
    <div ref={rowRef} className="frame-row" hidden={!isShown}>
      {layout.frame.tree && (
        <Tree
          home={home}
          activePath={sourceTab?.place ?? null}
          follow={treeFollows}
          filterKey={treeFilter}
          favourites={favourites}
          onOpen={(place) => {
            if (sourceTab !== undefined) {
              paneOfTab(sourceTab.key)?.openPlace(place);
            }
          }}
          onClose={() => {
            if (sourceTab !== undefined) paneOfTab(sourceTab.key)?.focusList();
            dispatch({ type: "toggleTree" });
          }}
        />
      )}
      <div
        ref={frameRef}
        className="frame"
        style={{
          gridTemplateColumns: `minmax(0, ${split}fr) auto minmax(0, ${1 - split}fr)`,
        }}
      >
        {layout.panes.map((pane, paneIndex) => (
          <div
            key={paneIndex === 0 ? "left" : "right"}
            className="frame-strip"
            data-area={`pane-${paneIndex}`}
            style={{ gridColumn: COLUMNS[paneIndex] }}
          >
            <TabStrip
              pane={paneIndex}
              tabs={pane.tabs}
              active={pane.active}
              isSource={paneIndex === layout.frame.source}
              onActivate={(index) => {
                dispatch({ type: "focusPane", pane: paneIndex });
                dispatch({
                  type: "tabs",
                  pane: paneIndex,
                  action: { type: "activate", index },
                });
              }}
              onClose={(index) =>
                dispatch({
                  type: "tabs",
                  pane: paneIndex,
                  action: { type: "close", index, key: nextTabKey() },
                })
              }
              onNew={() => {
                dispatch({ type: "focusPane", pane: paneIndex });
                dispatch({
                  type: "tabs",
                  pane: paneIndex,
                  action: { type: "new", key: nextTabKey() },
                });
              }}
              onMenu={(index, x, y, invoker) =>
                openMenu({
                  area: "tab",
                  x,
                  y,
                  args: { pane: paneIndex, index },
                  returnFocus: invoker,
                })
              }
              onDrop={(index, target, screen) => {
                if (target === "tear-off") {
                  void openTabInNewWindow(
                    layout,
                    { pane: paneIndex, index },
                    screen,
                    update,
                  );
                  return;
                }
                if (target.pane === paneIndex) {
                  // The dragged tab is shown where it lands, as in a browser.
                  const to =
                    target.index > index ? target.index - 1 : target.index;
                  dispatch({
                    type: "tabs",
                    pane: paneIndex,
                    action: { type: "moveTo", index, to: target.index },
                  });
                  dispatch({
                    type: "tabs",
                    pane: paneIndex,
                    action: { type: "activate", index: to },
                  });
                } else {
                  dispatch({
                    type: "moveTab",
                    pane: paneIndex,
                    index,
                    key: nextTabKey(),
                    to: target.index,
                  });
                }
                dispatch({ type: "focusPane", pane: target.pane });
              }}
            />
          </div>
        ))}
        {/* biome-ignore lint/a11y/useSemanticElements: a focusable window splitter (an ARIA separator with a value); <hr> takes neither focus nor a value. */}
        <div
          className="frame-splitter"
          role="separator"
          aria-orientation="vertical"
          aria-label="Pane split"
          aria-valuenow={Math.round(split * 100)}
          aria-valuemin={SPLIT_MIN * 100}
          aria-valuemax={SPLIT_MAX * 100}
          tabIndex={0}
          onPointerDown={onSplitterPointerDown}
          onPointerMove={(e) => {
            if (dragRef.current !== null) drag(splitAt(e.clientX));
          }}
          onLostPointerCapture={() => {
            const value = dragRef.current;
            if (value === null) return;
            dispatch({ type: "split", value });
            drag(null);
          }}
          onDoubleClick={() => dispatch({ type: "split", value: 0.5 })}
          onKeyDown={onSplitterKeyDown}
        />
        {mounted.map(({ tab, paneIndex, isTabShown }) => (
          <div
            key={tab.key}
            className="frame-pane"
            data-area={`pane-${paneIndex}`}
            style={{ gridColumn: COLUMNS[paneIndex] }}
            hidden={!isTabShown}
          >
            <Pane
              tab={tab.key}
              startAddress={tab.place}
              isActive={
                isShown && isTabShown && paneIndex === layout.frame.source
              }
              onActivate={() =>
                dispatch({ type: "focusPane", pane: paneIndex })
              }
              onPlaceChange={(place) =>
                dispatch({ type: "tabPlace", key: tab.key, place })
              }
              sort={{
                field: tab.sort,
                descending: tab.descending,
                foldersFirst: tab.folders_first,
              }}
              onSortChange={(sort) =>
                dispatch({ type: "tabSort", key: tab.key, sort })
              }
              zoom={tab.zoom}
              onZoomChange={(zoom) =>
                dispatch({ type: "tabZoom", key: tab.key, zoom })
              }
              view={viewOf(tab.view)}
              onViewChange={(view) =>
                dispatch({ type: "tabView", key: tab.key, view })
              }
              keepZoom={tab.keep_zoom}
              onKeepZoomChange={(on) =>
                dispatch({ type: "tabKeepZoom", key: tab.key, on })
              }
              columns={tab.columns}
              onColumnsChange={(columns) =>
                dispatch({ type: "tabColumns", key: tab.key, columns })
              }
              group={groupOf(tab.group)}
              onGroupChange={(group) =>
                dispatch({ type: "tabGroup", key: tab.key, group })
              }
            />
          </div>
        ))}
      </div>
    </div>
  );
}
