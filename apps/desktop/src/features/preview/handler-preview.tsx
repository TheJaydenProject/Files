import { useEffect, useRef, useState } from "react";
import { commands, type HostRect } from "../../bindings";
import { getOverlay, subscribeOverlay } from "../../overlay";
import "./preview.css";

/** How often Files looks whether the handler's window moved or its process ended. */
const CHECK_MS = 1000;

/**
 * The last number a panel took: each showing gets its own, so a hide that lands late
 * (React mounts twice in development; a quick change of file does the same) leaves a
 * newer showing's handler alone.
 */
let lastOwner = 0;

/**
 * A new showing's number. Taken through a call: the React Compiler reads a plain alias
 * of a module variable (`const owner = lastOwner`) as the variable itself, so a late
 * hide named the newer showing and unloaded its handler (seen in the app).
 */
export function takeOwner(): number {
  lastOwner += 1;
  return lastOwner;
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

type Showing = "asking" | "shown" | { message: string };

/**
 * A kind Files can't read itself, shown by the preview handler Windows has for it
 * (B-26): Windows' own window, kept over this empty area. Nothing on the page can draw
 * over that window, so while one of Files' dialogs is open it steps aside. `fallback`
 * is said when the kind has no handler, or handlers are off.
 */
export function HandlerPreview({
  path,
  fallback,
}: {
  path: string;
  fallback: string;
}) {
  const [showing, setShowing] = useState<Showing>("asking");
  const areaRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const area = areaRef.current;
    if (area === null) return;
    const owner = takeOwner();
    let isCurrent = true;
    let isShown = false;
    let isEnded = false;
    let last: HostRect | null = null;
    setShowing("asking");

    const rectNow = () =>
      hostRectOf(area.getBoundingClientRect(), window.devicePixelRatio);
    const hide = () => commands.previewHostHide({ owner });
    const end = (message: string) => {
      isEnded = true;
      isShown = false;
      setShowing({ message });
      void hide();
    };
    const place = async () => {
      if (!isCurrent || isEnded) return;
      if (getOverlay() !== null) {
        if (isShown) {
          isShown = false;
          last = null;
          await hide();
        }
        return;
      }
      const rect = rectNow();
      if (isShown && last !== null && isSameRect(rect, last)) return;
      last = rect;
      const answer = await commands.previewHostShow({ path, rect, owner });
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
      }
    };

    void place();
    const resized = new ResizeObserver(() => void place());
    resized.observe(area);
    const unsubscribe = subscribeOverlay(() => void place());
    // The panel can move without changing size, and the handler's process can end.
    const timer = setInterval(() => {
      if (!isShown) return;
      void place();
      void commands.previewHostCheck({ path, owner }).then((answer) => {
        if (isCurrent && isShown && answer.status === "error") {
          end(answer.error.message);
        }
      });
    }, CHECK_MS);
    return () => {
      isCurrent = false;
      resized.disconnect();
      unsubscribe();
      clearInterval(timer);
      void hide();
    };
  }, [path, fallback]);

  const extension = path.slice(path.lastIndexOf(".")).toLowerCase();
  return (
    <div ref={areaRef} className="preview-host">
      {typeof showing === "object" && (
        <p className="preview-message" role="status">
          {showing.message}
        </p>
      )}
      {showing === "shown" && (
        <p className="preview-host-note" role="status">
          {`Shown by the preview handler Windows has for ${extension} files.`}
        </p>
      )}
    </div>
  );
}
