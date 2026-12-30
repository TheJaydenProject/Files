import {
  type MouseEvent,
  type ReactNode,
  useEffect,
  useRef,
  useState,
} from "react";
import { commands, events, type MaxButtonLook } from "../../bindings";
import { openMenu } from "../../menu";
import { NotesBell } from "../notifications/notes-view";
import "./titlebar.css";

/** Segoe Fluent Icons' window-button glyphs, the ones Windows 11 draws itself. */
const GLYPHS = {
  menu: "\uE700",
  minimize: "\uE921",
  maximize: "\uE922",
  restore: "\uE923",
  close: "\uE8BB",
};

/**
 * The window's own titlebar, since Windows' is turned off (DESIGN Part II, "Panes,
 * tabs, views"): press and drag to move the window, double-click to maximize or
 * restore, and the three window buttons. Keyboard users have Windows' own keys
 * (Win+Up, Win+Down, Alt+F4). `children` sit after the title: the window tabs, or
 * the viewer's toolbar. The viewer has no main menu or notifications bell.
 */
export function Titlebar(props: {
  children?: ReactNode;
  /** "Files" unless given. */
  title?: string;
  /** The main menu and the bell; on unless turned off. */
  showsMenu?: boolean;
  /** What the close button does; closes the window unless given (the PDF reader saves
   * its ink first). */
  onClose?: () => void;
}) {
  const { children, onClose } = props;
  const title = props.title ?? "Files";
  const showsMenu = props.showsMenu ?? true;
  const [isMaximized, setIsMaximized] = useState(false);
  /** The maximize button's look; Windows owns the mouse there (Snap Layouts). */
  const [maxLook, setMaxLook] = useState<MaxButtonLook>("normal");
  const maxRef = useRef<HTMLButtonElement>(null);

  // A native window covers the maximize button so Windows 11 shows Snap Layouts on
  // hover (DESIGN B-25); it follows the button whenever the page resizes.
  useEffect(() => {
    const button = maxRef.current;
    if (button === null) return;
    let frame = 0;
    const place = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        const r = button.getBoundingClientRect();
        void commands.windowPlaceMaxButton({
          x: r.x,
          y: r.y,
          width: r.width,
          height: r.height,
        });
      });
    };
    place();
    const observer = new ResizeObserver(place);
    observer.observe(document.documentElement);
    const unlisten = events.windowButtonState.listen((event) =>
      setMaxLook(event.payload.look),
    );
    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
      void unlisten.then((stop) => stop());
    };
  }, []);

  useEffect(() => {
    let isDisposed = false;
    void commands.windowIsMaximized().then((result) => {
      if (!isDisposed && result.status === "ok") setIsMaximized(result.data);
    });
    const unlisten = events.windowStateChanged.listen((event) =>
      setIsMaximized(event.payload.maximized),
    );
    return () => {
      isDisposed = true;
      void unlisten.then((stop) => stop());
    };
  }, []);

  const onBarMouseDown = (e: MouseEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    // Buttons and window tabs (with their ×) take their own presses.
    if (e.target instanceof Element && e.target.closest("button, .tab")) return;
    e.preventDefault();
    // The second press of a double-click arrives here too; a drag would swallow it.
    if (e.detail === 2) void commands.windowToggleMaximize();
    else void commands.windowStartDrag();
  };

  // A right-click opens the window menu, as on Windows' own titlebar; a window tab
  // opens its own menu instead.
  const onBarContextMenu = (e: MouseEvent<HTMLDivElement>) => {
    e.preventDefault();
    if (e.target instanceof Element && e.target.closest(".tab")) return;
    void commands.windowShowMenu().then((result) => {
      if (result.status === "error") {
        console.error(`The window menu didn't open: ${result.error.message}`);
      }
    });
  };

  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: a drag handle for the mouse, as Windows' own titlebar is; keyboard users move windows with Win+arrows.
    <div
      className="titlebar"
      onMouseDown={onBarMouseDown}
      onContextMenu={onBarContextMenu}
    >
      <span className="titlebar-title">{title}</span>
      {children}
      <div className="titlebar-buttons">
        {showsMenu && <NotesBell />}
        {/* The main menu (DESIGN Part II, "main (three-bars button)"). */}
        {showsMenu && (
          <button
            type="button"
            className="titlebar-button"
            aria-label="Main menu"
            aria-haspopup="menu"
            title="Main menu"
            onClick={(e) => {
              const r = e.currentTarget.getBoundingClientRect();
              openMenu({
                area: "main",
                x: r.left,
                y: r.bottom,
                returnFocus: e.currentTarget,
              });
            }}
          >
            <span aria-hidden="true">{GLYPHS.menu}</span>
          </button>
        )}
        <button
          type="button"
          className="titlebar-button"
          aria-label="Minimize"
          title="Minimize"
          onClick={() => void commands.windowMinimize()}
        >
          <span aria-hidden="true">{GLYPHS.minimize}</span>
        </button>
        <button
          ref={maxRef}
          type="button"
          className="titlebar-button"
          data-look={maxLook}
          aria-label={isMaximized ? "Restore" : "Maximize"}
          title={isMaximized ? "Restore" : "Maximize"}
          onClick={() => void commands.windowToggleMaximize()}
        >
          <span aria-hidden="true">
            {isMaximized ? GLYPHS.restore : GLYPHS.maximize}
          </span>
        </button>
        <button
          type="button"
          className="titlebar-button titlebar-close"
          aria-label="Close"
          title="Close"
          onClick={() => {
            if (onClose === undefined) void commands.windowClose();
            else onClose();
          }}
        >
          <span aria-hidden="true">{GLYPHS.close}</span>
        </button>
      </div>
    </div>
  );
}
