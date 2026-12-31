import { useEffect, useRef, useState } from "react";
import { commands, type HostRect } from "../../bindings";
import { getOverlay, subscribeOverlay } from "../../overlay";
import { FLOATING, hasRoom, isCovered, isUnderModal } from "./handler-cover";
import "./preview.css";

/** How often Files looks whether the handler's process ended. */
const CHECK_MS = 1000;
/** How often Files looks whether the panel moved without changing size. */
const FOLLOW_MS = 200;

/**
 * The last number a showing took: each gets its own, so a hide that lands late (React
 * mounts twice in development; a quick change of file does the same) leaves a newer
 * showing's handler alone.
 */
let lastOwner = 0;
/** The last number a preview panel took: each has its own handler (13A fix X7). */
let lastPanel = 0;

/**
 * A new showing's number. Taken through a call: the React Compiler reads a plain alias
 * of a module variable (`const owner = lastOwner`) as the variable itself, so a late
 * hide named the newer showing and unloaded its handler (seen in the app).
 */
export function takeOwner(): number {
  lastOwner += 1;
  return lastOwner;
}

/** A new preview panel's number, kept for the panel's life. */
export function takePanel(): number {
  lastPanel += 1;
  return lastPanel;
}

/** The area's place in the window's own pixels, from the page's. */
export function hostRectOf(
  box: { left: number; top: number; width: number; height: number },
  pixelRatio: number,
): HostRect {
  return {
    x: Math.round(box.left * pixelRatio),
    y: Math.round(box.top * pixelRatio),
    width: Math.round(box.width * pixelRatio),
    height: Math.round(box.height * pixelRatio),
  };
}

export function isSameRect(a: HostRect, b: HostRect): boolean {
  return (
    a.x === b.x && a.y === b.y && a.width === b.width && a.height === b.height
  );
}

/**
 * `ask`, run only once its last run has answered: a slow handler's checks don't pile up,
 * each holding one of the app's threads while it waits (13A second round, Y2).
 */
export function oneAtATime(ask: () => Promise<unknown>): () => void {
  let isOut = false;
  return () => {
    if (isOut) return;
    isOut = true;
    void ask().finally(() => {
      isOut = false;
    });
  };
}

type Showing =
  | "asking"
  | "shown"
  | { message: string }
  /** Files closed the handler, to work on the file or to hide (X5). */
  | "closed";

/**
 * A kind Files can't read itself, shown by the preview handler Windows has for it
 * (B-26): Windows' own window, kept over this empty area. Nothing on the page can draw
 * over that window, so it steps aside, still loaded, for any of Files' menus, dialogs,
 * job cards or notes over the panel (X6); an empty or hidden panel shows none (X7).
 * `panel` is the preview panel's number; `fallback` is said when the kind has no
 * handler, or handlers are off.
 */
export function HandlerPreview({
  path,
  panel,
  fallback,
}: {
  path: string;
  panel: number;
  fallback: string;
}) {
  const [showing, setShowing] = useState<Showing>("asking");
  // Raised by Show again once Files closed the handler.
  const [tries, setTries] = useState(0);
  const areaRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    void tries;
    const area = areaRef.current;
    if (area === null) return;
    const owner = takeOwner();
    let isCurrent = true;
    let isShown = false;
    let isEnded = false;
    // Unknown at first: the panel's window may still be hidden from a showing before.
    let isConcealed: boolean | null = null;
    let last: HostRect | null = null;
    let frame = 0;
    setShowing("asking");

    const rectNow = () =>
      hostRectOf(area.getBoundingClientRect(), window.devicePixelRatio);
    const hide = () => commands.previewHostHide({ owner, panel });
    const end = (message: string) => {
      isEnded = true;
      isShown = false;
      setShowing({ message });
      void hide();
    };
    /** Whether a dialog, or something of Files' floating over the panel, covers it. */
    const isCoveredNow = () => {
      if (getOverlay() !== null || isUnderModal(area, document)) return true;
      const floating = [...document.querySelectorAll(FLOATING)]
        .filter((element) => !area.contains(element) && !element.contains(area))
        .map((element) => element.getBoundingClientRect());
      return isCovered(area.getBoundingClientRect(), floating);
    };
    const conceal = (hidden: boolean) => {
      if (hidden === isConcealed) return;
      isConcealed = hidden;
      void commands.previewHostConceal({ panel, hidden });
    };
    const place = async () => {
      if (!isCurrent || isEnded) return;
      const rect = rectNow();
      // Nothing shows at no size: a hidden pane tab or window tab, or an empty panel.
      if (!hasRoom(rect)) {
        conceal(true);
        return;
      }
      conceal(isCoveredNow());
      if (isShown && last !== null && isSameRect(rect, last)) return;
      last = rect;
      const answer = await commands.previewHostShow({
        path,
        rect,
        owner,
        panel,
      });
      // Unmounted while it asked: a show that landed after the hide is taken back, and
      // only it, as the hide names this showing.
      if (!isCurrent) {
        void hide();
        return;
      }
      if (answer.status === "error") {
        end(answer.error.message);
      } else if (!answer.data) {
        isEnded = true;
        setShowing({ message: fallback });
      } else {
        isShown = true;
        setShowing("shown");
        // A cover that came before the handler did: said again, now it has a window.
        if (isConcealed === true) {
          void commands.previewHostConceal({ panel, hidden: true });
        }
      }
    };

    void place();
    const resized = new ResizeObserver(() => void place());
    resized.observe(area);
    const unsubscribe = subscribeOverlay(() => void place());
    // A menu, dialog, job card or note coming or going over the panel: looked at once
    // a frame, however many changes the page made in it.
    const floating = new MutationObserver(() => {
      if (!isShown || frame !== 0) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        if (isShown) conceal(isCoveredNow());
      });
    });
    floating.observe(document.body, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ["open", "class", "style", "hidden"],
    });
    // The panel can move without changing size (B-M1).
    const follow = setInterval(() => {
      if (isShown) void place();
    }, FOLLOW_MS);
    // The handler's process can end, and Files can close the handler.
    const checkNow = oneAtATime(() =>
      commands.previewHostCheck({ path, owner, panel }).then((answer) => {
        if (!isCurrent || !isShown) return;
        if (answer.status === "error") {
          end(answer.error.message);
        } else if (!answer.data) {
          // Closed so Files could work on the file (X5): not shown again on its own, as
          // a handler given the path would hold the file again.
          isEnded = true;
          isShown = false;
          setShowing("closed");
        }
      }),
    );
    const check = setInterval(() => {
      if (isShown) checkNow();
    }, CHECK_MS);
    return () => {
      isCurrent = false;
      resized.disconnect();
      unsubscribe();
      floating.disconnect();
      cancelAnimationFrame(frame);
      clearInterval(follow);
      clearInterval(check);
      void hide();
    };
  }, [path, panel, fallback, tries]);

  const extension = path.slice(path.lastIndexOf(".")).toLowerCase();
  return (
    <div ref={areaRef} className="preview-host">
      {showing === "asking" && (
        <p className="preview-message" role="status">
          Loading the preview…
        </p>
      )}
      {typeof showing === "object" && (
        <p className="preview-message" role="status">
          {showing.message}
        </p>
      )}
      {showing === "closed" && (
        <div className="preview-message">
          <p role="status">The preview closed.</p>
          <button
            type="button"
            className="button"
            onClick={() => setTries((n) => n + 1)}
          >
            Show again
          </button>
        </div>
      )}
      {showing === "shown" && (
        <p className="preview-host-note" role="status">
          {`Shown by the preview handler Windows has for ${extension} files.`}
        </p>
      )}
    </div>
  );
}
