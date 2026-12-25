import { type Tab, tabTitle } from "./tabs-model";

interface TabStripProps {
  pane: number;
  tabs: readonly Tab[];
  active: number;
  isSource: boolean;
  onActivate(index: number): void;
  onClose(index: number): void;
  onNew(): void;
  /** Opens the tab menu at (x, y); `invoker` gets the focus back afterwards. */
  onMenu(index: number, x: number, y: number, invoker: HTMLElement): void;
}

/**
 * One pane's tabs (DESIGN Part II, "Panes, tabs, views"). A middle click closes a tab;
 * right-click, the menu key or Shift+F10 opens the tab menu.
 */
export function TabStrip({
  pane,
  tabs,
  active,
  isSource,
  onActivate,
  onClose,
  onNew,
  onMenu,
}: TabStripProps) {
  return (
    <div className="tab-strip" data-source={isSource}>
      <div
        className="tab-strip-tabs"
        role="tablist"
        aria-label={pane === 0 ? "Left pane tabs" : "Right pane tabs"}
      >
        {tabs.map((tab, index) => {
          const title = tabTitle(tab.place) || tab.place;
          const isShown = index === active;
          return (
            <div key={tab.key} className="tab" data-shown={isShown}>
              <button
                type="button"
                role="tab"
                className="tab-button"
                aria-selected={isShown}
                tabIndex={isShown ? 0 : -1}
                title={tab.place}
                onClick={() => onActivate(index)}
                // The middle button would otherwise start autoscroll.
                onMouseDown={(e) => {
                  if (e.button === 1) e.preventDefault();
                }}
                onAuxClick={(e) => {
                  if (e.button === 1) onClose(index);
                }}
                onContextMenu={(e) => {
                  e.preventDefault();
                  onMenu(index, e.clientX, e.clientY, e.currentTarget);
                }}
                onKeyDown={(e) => {
                  const isMenuKey =
                    e.key === "ContextMenu" || (e.shiftKey && e.key === "F10");
                  if (!isMenuKey) return;
                  e.preventDefault();
                  e.stopPropagation();
                  const r = e.currentTarget.getBoundingClientRect();
                  onMenu(index, r.left, r.bottom, e.currentTarget);
                }}
              >
                {title}
              </button>
              {/* The pointer twin of Ctrl+W and the tab menu's "Close the tab", hidden
                  from assistive tech, which uses those: a button here would put a non-tab
                  inside the tab list. */}
              <span
                className="tab-close"
                aria-hidden="true"
                onClick={() => onClose(index)}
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
        aria-label="New tab"
        title="New tab (Ctrl+T)"
        onClick={onNew}
      >
        +
      </button>
    </div>
  );
}
