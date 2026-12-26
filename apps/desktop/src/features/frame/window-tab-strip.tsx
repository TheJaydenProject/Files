import { openMenu } from "../../menu";
import { windowTabControls } from "./active-window-tabs";
import type { Layout } from "./layout-model";
import { measureStrips, useTabDrag } from "./use-tab-drag";
import {
  moveWindowTabToNewWindow,
  type WindowTabsUpdate,
} from "./use-window-tabs";
import {
  type WindowTabs,
  windowTabsReducer,
  windowTabTitle,
} from "./window-tabs-model";

/** Both panes' folders, for the window tab's tooltip. */
function foldersOf(layout: Layout): string {
  return layout.panes
    .map((p) => p.tabs[p.active]?.place ?? layout.home)
    .join("\n");
}

/**
 * The window's tabs in the titlebar (DESIGN FR-2), shown once there are two: a window
 * with one window tab looks as it always did. A click shows a window tab; a middle
 * click or its × closes it; right-click, the menu key or Shift+F10 opens its menu;
 * dragging reorders it or, dropped away from the row, opens it in a new window.
 */
export function WindowTabsBar({
  windowTabs,
  update,
}: {
  windowTabs: WindowTabs;
  update: WindowTabsUpdate;
}) {
  const drag = useTabDrag({
    measure: (pressed) => {
      const strip = pressed.closest<HTMLElement>(".window-tab-strip");
      return measureStrips(strip === null ? [] : [strip]);
    },
    onDrop: (index, target, screen) => {
      if (target === "tear-off") {
        const tab = windowTabs.tabs[index];
        if (tab !== undefined) {
          void moveWindowTabToNewWindow(windowTabs, tab.key, screen, update);
        }
        return;
      }
      // The dragged window tab is shown where it lands, as in a browser.
      const landed = target.index > index ? target.index - 1 : target.index;
      update((s) =>
        windowTabsReducer(
          windowTabsReducer(s, { type: "moveTo", index, to: target.index }),
          { type: "activate", index: landed },
        ),
      );
    },
  });
  if (windowTabs.tabs.length < 2) return null;
  const openTabMenu = (
    index: number,
    x: number,
    y: number,
    invoker: HTMLElement,
  ) =>
    openMenu({
      area: "windowTab",
      x,
      y,
      args: { index },
      returnFocus: invoker,
    });
  const dragged =
    drag.dragged === null ? undefined : windowTabs.tabs[drag.dragged];

  return (
    <div className="tab-strip window-tab-strip">
      <div className="tab-strip-tabs" role="tablist" aria-label="Window tabs">
        {windowTabs.tabs.map((tab, index) => {
          const isShown = index === windowTabs.active;
          return (
            <div
              key={tab.key}
              className="tab"
              data-shown={isShown}
              data-dragging={dragged === tab}
            >
              <button
                type="button"
                role="tab"
                className="tab-button"
                aria-selected={isShown}
                tabIndex={isShown ? 0 : -1}
                title={foldersOf(tab.layout)}
                onClick={() => {
                  if (drag.isDragClick()) return;
                  update((s) =>
                    windowTabsReducer(s, { type: "activate", index }),
                  );
                }}
                {...drag.handlers(index)}
                // The middle button would otherwise start autoscroll.
                onMouseDown={(e) => {
                  if (e.button === 1) e.preventDefault();
                }}
                onAuxClick={(e) => {
                  if (e.button === 1) {
                    update((s) =>
                      windowTabsReducer(s, { type: "close", index }),
                    );
                  }
                }}
                onContextMenu={(e) => {
                  e.preventDefault();
                  e.stopPropagation();
                  openTabMenu(index, e.clientX, e.clientY, e.currentTarget);
                }}
                onKeyDown={(e) => {
                  const isMenuKey =
                    e.key === "ContextMenu" || (e.shiftKey && e.key === "F10");
                  if (!isMenuKey) return;
                  e.preventDefault();
                  e.stopPropagation();
                  const r = e.currentTarget.getBoundingClientRect();
                  openTabMenu(index, r.left, r.bottom, e.currentTarget);
                }}
              >
                {windowTabTitle(tab.layout)}
              </button>
              {/* The pointer twin of Ctrl+Alt+W and the menu's "Close the window tab",
                  hidden from assistive tech, which uses those. */}
              <span
                className="tab-close"
                aria-hidden="true"
                onClick={() =>
                  update((s) => windowTabsReducer(s, { type: "close", index }))
                }
              >
                ×
              </span>
            </div>
          );
        })}
      </div>
      <button
        type="button"
        className="tab-new"
        aria-label="New window tab"
        title="New window tab (Ctrl+Alt+T)"
        onClick={() => windowTabControls.newTab()}
      >
        +
      </button>
      {dragged !== undefined && drag.pointer !== null && (
        <div
          className="tab-ghost"
          aria-hidden="true"
          style={{ left: drag.pointer.x + 14, top: drag.pointer.y + 14 }}
        >
          {windowTabTitle(dragged.layout)}
          {drag.isTearOff && <span className="tab-ghost-note">New window</span>}
        </div>
      )}
      {drag.marker !== null && (
        <div
          className="tab-drop-marker"
          aria-hidden="true"
          style={{
            left: drag.marker.left - 1,
            top: drag.marker.top,
            height: drag.marker.height,
          }}
        />
      )}
    </div>
  );
}
