import {
  type KeyboardEvent,
  type PointerEvent,
  useEffect,
  useRef,
  useState,
} from "react";
import { commands } from "../../bindings";
import { SPLIT_STEP } from "../../commands/frame-commands";
import { Pane } from "../panes/pane";
import { setFrameControls } from "./active-frame";
import {
  clampSplit,
  defaultLayout,
  type Layout,
  type LayoutAction,
  layoutFromDto,
  layoutReducer,
  layoutToDto,
  SPLIT_MAX,
  SPLIT_MIN,
} from "./layout-model";
import "./frame.css";

/** The two panes and the split between them (DESIGN Part II, "Panes, tabs, views"). */
export function Frame({ home }: { home: string }) {
  const [layout, setLayout] = useState<Layout | null>(null);
  /** Where each pane opened; after that a pane navigates by itself. */
  const [startPlaces, setStartPlaces] = useState<string[] | null>(null);
  /** The split while it is dragged; the layout (and state.toml) gets it on release. */
  const [dragSplit, setDragSplit] = useState<number | null>(null);
  /** The same, set at once: the release can arrive before the last move has rendered. */
  const dragRef = useRef<number | null>(null);
  const frameRef = useRef<HTMLDivElement>(null);
  /** The layout last loaded or sent to Rust, so the same one isn't saved twice. */
  const savedRef = useRef<Layout | null>(null);

  const dispatch = (action: LayoutAction) =>
    setLayout((l) => (l === null ? l : layoutReducer(l, action)));

  useEffect(() => {
    let isDisposed = false;
    void commands.layoutGet().then((result) => {
      if (isDisposed) return;
      if (result.status === "error") {
        console.error(`The saved layout didn't load: ${result.error.message}`);
      }
      const loaded =
        result.status === "ok"
          ? layoutFromDto(result.data, home)
          : defaultLayout(home);
      savedRef.current = loaded;
      setLayout(loaded);
      setStartPlaces(loaded.panes.map((p) => p.tabs[p.active]?.place ?? home));
    });
    return () => {
      isDisposed = true;
    };
  }, [home]);

  // Rust writes state.toml at most twice a second however often this runs.
  useEffect(() => {
    if (layout === null || layout === savedRef.current) return;
    savedRef.current = layout;
    void commands.layoutSave({ layout: layoutToDto(layout) });
  }, [layout]);

  useEffect(() => {
    const apply = (action: LayoutAction) =>
      setLayout((l) => (l === null ? l : layoutReducer(l, action)));
    setFrameControls({
      switchPane: () => apply({ type: "switchPane" }),
      moveSplit: (by) =>
        setLayout((l) =>
          l === null
            ? l
            : layoutReducer(l, { type: "split", value: l.frame.split + by }),
        ),
      resetSplit: () => apply({ type: "split", value: 0.5 }),
    });
    return () => setFrameControls(null);
  }, []);

  if (layout === null || startPlaces === null) return null;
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

  const pane = (index: number) => (
    <Pane
      // One listing per pane until tabs arrive (Task 2.2).
      tab={index + 1}
      startAddress={startPlaces[index] ?? home}
      isActive={layout.frame.source === index}
      onActivate={() => dispatch({ type: "focusPane", pane: index })}
      onPlaceChange={(place) => dispatch({ type: "place", pane: index, place })}
    />
  );

  return (
    <div
      ref={frameRef}
      className="frame"
      style={{
        gridTemplateColumns: `minmax(0, ${split}fr) auto minmax(0, ${1 - split}fr)`,
      }}
    >
      {pane(0)}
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
      {pane(1)}
    </div>
  );
}
