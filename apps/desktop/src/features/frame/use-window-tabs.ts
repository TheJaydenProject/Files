import { useEffect, useRef, useState } from "react";
import { commands } from "../../bindings";
import { setWindowTabControls } from "./active-window-tabs";
import { layoutToDto } from "./layout-model";
import type { Point } from "./tab-drag";
import {
  newWindowTab,
  type WindowTabs,
  windowTabsFromDto,
  windowTabsReducer,
  windowTabsToDto,
} from "./window-tabs-model";

export type WindowTabsUpdate = (change: (s: WindowTabs) => WindowTabs) => void;

/** The keys of every pane tab in window tab `windowTab` of `s`. */
function paneTabKeys(s: WindowTabs, windowTab: number): number[] {
  const tab = s.tabs.find((t) => t.key === windowTab);
  return tab?.layout.panes.flatMap((p) => p.tabs.map((t) => t.key)) ?? [];
}

/**
 * Opens window tab `key` in a new window (DESIGN B-13), under `screen` when it was
 * dragged there, and takes it out of this window only once the new one is open.
 */
export async function moveWindowTabToNewWindow(
  s: WindowTabs,
  key: number,
  screen: Point | undefined,
  update: WindowTabsUpdate,
): Promise<void> {
  const tab = s.tabs.find((t) => t.key === key);
  if (tab === undefined || s.tabs.length < 2) return;
  const physical = (v: number) => Math.round(v * window.devicePixelRatio);
  const result = await commands.windowNewWithTab({
    layout: layoutToDto(tab.layout),
    x: screen === undefined ? null : physical(screen.x),
    y: screen === undefined ? null : physical(screen.y),
  });
  if (result.status === "error") {
    console.error(
      `The window tab didn't open in a new window: ${result.error.message}`,
    );
    return;
  }
  update((now) => windowTabsReducer(now, { type: "take", key }));
}

/**
 * The window's tabs (DESIGN FR-2): loaded from Rust once `home` is known, sent back on
 * every change (Rust writes state.toml at most twice a second), and offered to the
 * window-tab commands. A window tab that goes takes its panes' listings with it.
 */
export function useWindowTabs(home: string | null): {
  windowTabs: WindowTabs | null;
  update: WindowTabsUpdate;
} {
  const [windowTabs, setWindowTabs] = useState<WindowTabs | null>(null);
  /** The window tabs last loaded or sent to Rust, so the same ones aren't saved twice. */
  const savedRef = useRef<WindowTabs | null>(null);
  /** The latest window tabs, for commands that read them. */
  const stateRef = useRef<WindowTabs | null>(null);
  /** The window tabs as last rendered, to see which went. */
  const shownRef = useRef<WindowTabs | null>(null);

  const update: WindowTabsUpdate = (change) =>
    setWindowTabs((s) => (s === null ? s : change(s)));

  useEffect(() => {
    stateRef.current = windowTabs;
  });

  useEffect(() => {
    if (home === null) return;
    let isDisposed = false;
    void commands.layoutGet().then((result) => {
      if (isDisposed) return;
      if (result.status === "error") {
        console.error(`The saved layout didn't load: ${result.error.message}`);
      }
      const loaded = windowTabsFromDto(
        result.status === "ok" ? result.data : { tabs: [], active: 0 },
        home,
      );
      savedRef.current = loaded;
      setWindowTabs(loaded);
    });
    return () => {
      isDisposed = true;
    };
  }, [home]);

  useEffect(() => {
    if (windowTabs === null || windowTabs === savedRef.current) return;
    savedRef.current = windowTabs;
    void commands.layoutSave({ layout: windowTabsToDto(windowTabs) });
  }, [windowTabs]);

  // A window tab closed or torn off stops its panes' listings here.
  useEffect(() => {
    const before = shownRef.current;
    shownRef.current = windowTabs;
    if (before === null || windowTabs === null) return;
    const kept = new Set(windowTabs.tabs.map((t) => t.key));
    for (const gone of before.tabs.filter((t) => !kept.has(t.key))) {
      for (const tab of paneTabKeys(before, gone.key)) {
        void commands.listingClose({ tab });
      }
    }
  }, [windowTabs]);

  useEffect(() => {
    const change: WindowTabsUpdate = (fn) =>
      setWindowTabs((s) => (s === null ? s : fn(s)));
    const shownOr = (s: WindowTabs, index?: number) => index ?? s.active;
    setWindowTabControls({
      newTab: () => {
        const s = stateRef.current;
        const from = s?.tabs[s.active]?.layout;
        if (from === undefined) return;
        const tab = newWindowTab(from);
        change((now) => windowTabsReducer(now, { type: "insert", tab }));
      },
      close: (index) =>
        change((s) =>
          windowTabsReducer(s, { type: "close", index: shownOr(s, index) }),
        ),
      closeOthers: (index) =>
        change((s) =>
          windowTabsReducer(s, {
            type: "closeOthers",
            index: shownOr(s, index),
          }),
        ),
      next: () => change((s) => windowTabsReducer(s, { type: "next" })),
      previous: () => change((s) => windowTabsReducer(s, { type: "previous" })),
      move: (by, index) =>
        change((s) =>
          windowTabsReducer(s, { type: "move", index: shownOr(s, index), by }),
        ),
      toNewWindow: (index) => {
        const s = stateRef.current;
        const tab = s?.tabs[index ?? s.active];
        if (s === null || tab === undefined) return;
        void moveWindowTabToNewWindow(s, tab.key, undefined, change);
      },
      count: () => stateRef.current?.tabs.length ?? 1,
    });
    return () => setWindowTabControls(null);
  }, []);

  return { windowTabs, update };
}
