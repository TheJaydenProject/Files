import { useEffect, useRef, useState } from "react";
import {
  commands,
  type JobId,
  type Rect,
  type UsageTile,
  type UsageView_Serialize as UsageView,
} from "../../bindings";
import { formatSize } from "../../lib/format-size";
import { startJobWith, useJobs } from "../ops/jobs";
import { Turns } from "./turns";
import "./usage.css";

/** A tile this small gets no label: it would only be clipped. */
const LABEL_MIN = { width: 56, height: 28 };

/** A tile's place in pixels; the bindings let any f64 be null (NaN), here never. */
function placed(r: Rect): {
  left: number;
  top: number;
  width: number;
  height: number;
} {
  return { left: r.x ?? 0, top: r.y ?? 0, width: r.w ?? 0, height: r.h ?? 0 };
}

/** A share of the folder, 0 to 1, as a whole percent. */
function percent(share: number | null): number {
  return Math.round((share ?? 0) * 100);
}

/** The view's changes as usage_view takes them. */
type Change = {
  zoomInto?: number;
  zoomOut?: boolean;
  by?: UsageView["by"];
  colours?: UsageView["colours"];
};

/** Each tab's asks for a layout, whose answers can cross on the way back. */
const layouts = new Turns();

/**
 * The view after `asked`, laid out for `box`'s size; null before the walk is done, and
 * when a later ask (a resize, a click) overtook this one.
 */
async function viewAfter(
  tab: number,
  box: HTMLElement | null,
  asked: Change,
): Promise<UsageView | null> {
  if (box === null) return null;
  const turn = layouts.begin(tab);
  const view = await commands.usageView({
    tab,
    width: box.clientWidth,
    height: box.clientHeight,
    zoomInto: asked.zoomInto ?? null,
    zoomOut: asked.zoomOut ?? false,
    by: asked.by ?? null,
    colours: asked.colours ?? null,
  });
  return layouts.isLatest(tab, turn) ? view : null;
}

/**
 * Disk usage (DESIGN FR-8): a folder's tree as a treemap, each tile's area its bytes.
 * Rust walks the folder (a job) and lays the tiles out for the view's size; a folder
 * tile zooms in, Backspace or Up goes back out, Esc leaves. Hovering says what a tile
 * is (`usage_at`); the pane's cursor entry is outlined (`usage_locate`).
 */
export function TreemapView({
  tab,
  folder,
  cursorName,
  onClose,
}: {
  tab: number;
  folder: string;
  cursorName: string | null;
  onClose(): void;
}) {
  const [job, setJob] = useState<JobId | null>(null);
  const [view, setView] = useState<UsageView | null>(null);
  const [hover, setHover] = useState<UsageTile | null>(null);
  const [found, setFound] = useState<Rect | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const boxRef = useRef<HTMLDivElement>(null);
  const viewRef = useRef<HTMLElement>(null);
  const frame = useRef(0);
  const jobs = useJobs();

  useEffect(() => {
    let isCurrent = true;
    void startJobWith(
      "Disk usage",
      (channel) => commands.usageOpen({ tab, folder }, channel),
      (message) => {
        if (isCurrent) setProblem(message);
      },
    ).then((started) => {
      if (isCurrent) setJob(started);
    });
    return () => {
      isCurrent = false;
      void commands.usageClose({ tab });
    };
  }, [tab, folder]);

  const change = (asked: Change) =>
    void viewAfter(tab, boxRef.current, asked).then((next) => {
      if (next !== null) setView(next);
    });

  // Once the walk is done: the first tiles, and the pane's cursor entry outlined.
  const state = job === null ? undefined : jobs.get(job)?.state;
  useEffect(() => {
    if (state === "failed" || state === "cancelled") {
      setProblem(
        state === "cancelled"
          ? "Counting stopped."
          : "The folder couldn't be read.",
      );
      return;
    }
    if (state !== "done") return;
    void viewAfter(tab, boxRef.current, {}).then((next) => {
      if (next !== null) setView(next);
    });
    viewRef.current?.focus();
  }, [state, tab]);
  useEffect(() => {
    if (view === null || cursorName === null) return;
    void commands.usageLocate({ tab, name: cursorName }).then(setFound);
  }, [view, cursorName, tab]);

  // The view's size changes: the tiles are laid out again.
  useEffect(() => {
    const box = boxRef.current;
    if (box === null || state !== "done") return;
    const observer = new ResizeObserver(
      () =>
        void viewAfter(tab, box, {}).then((next) => {
          if (next !== null) setView(next);
        }),
    );
    observer.observe(box);
    return () => observer.disconnect();
  }, [state, tab]);

  const onMove = (x: number, y: number) => {
    cancelAnimationFrame(frame.current);
    frame.current = requestAnimationFrame(() => {
      void commands.usageAt({ tab, x, y }).then(setHover);
    });
  };

  const said = hover ?? null;
  return (
    <section
      ref={viewRef}
      className="usage"
      aria-label={`Disk usage of ${folder}`}
      tabIndex={-1}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.preventDefault();
          e.stopPropagation();
          onClose();
        } else if (e.key === "Backspace" || (e.altKey && e.key === "ArrowUp")) {
          e.preventDefault();
          e.stopPropagation();
          change({ zoomOut: true });
        }
      }}
    >
      <div className="usage-bar">
        <button
          type="button"
          className="button"
          disabled={!view?.canZoomOut}
          onClick={() => change({ zoomOut: true })}
        >
          Up
        </button>
        <span className="usage-crumbs" title={view?.folder}>
          {view?.crumbs.join(" › ") ?? folder}
        </span>
        <fieldset className="usage-choice">
          <legend className="usage-legend">Tiles</legend>
          {(["folders", "types"] as const).map((by) => (
            <label key={by}>
              <input
                type="radio"
                name={`usage-by-${tab}`}
                checked={(view?.by ?? "folders") === by}
                onChange={() => change({ by })}
              />
              {by === "folders" ? "Folders" : "Types"}
            </label>
          ))}
        </fieldset>
        <fieldset className="usage-choice">
          <legend className="usage-legend">Colours</legend>
          {(["kind", "age"] as const).map((colours) => (
            <label key={colours}>
              <input
                type="radio"
                name={`usage-colours-${tab}`}
                checked={(view?.colours ?? "kind") === colours}
                onChange={() => change({ colours })}
              />
              {colours === "kind" ? "Kind" : "Age"}
            </label>
          ))}
        </fieldset>
        <button type="button" className="button" onClick={onClose}>
          Close
        </button>
      </div>
      {/* biome-ignore lint/a11y/noStaticElementInteractions: hovering only says what a tile is; each tile is a button of its own. */}
      <div
        ref={boxRef}
        className="usage-box"
        onMouseMove={(e) => {
          const r = e.currentTarget.getBoundingClientRect();
          onMove(e.clientX - r.left, e.clientY - r.top);
        }}
        onMouseLeave={() => setHover(null)}
      >
        {problem !== null && (
          <p className="usage-message" role="alert">
            {problem}
          </p>
        )}
        {problem === null && view === null && (
          <p className="usage-message" role="status">
            Counting…
          </p>
        )}
        {view?.tiles.map((tile) => {
          const place = placed(tile.rect);
          return (
            <button
              key={`${tile.id}:${tile.name}`}
              type="button"
              className="usage-tile"
              data-colour={tile.colour}
              data-dir={tile.isDir}
              aria-label={`${tile.name}, ${formatSize(tile.bytes, 1024)}, ${percent(tile.share)}%`}
              style={place}
              onClick={() => {
                if (tile.isDir) change({ zoomInto: tile.id });
              }}
            >
              {place.width >= LABEL_MIN.width &&
                place.height >= LABEL_MIN.height && (
                  <span className="usage-label">
                    {tile.name}
                    <span className="usage-size">
                      {formatSize(tile.bytes, 1024)}
                    </span>
                  </span>
                )}
            </button>
          );
        })}
        {found !== null && (
          <span
            className="usage-found"
            aria-hidden="true"
            style={placed(found)}
          />
        )}
      </div>
      <p className="usage-status" role="status">
        {said !== null
          ? `${said.name}: ${formatSize(said.bytes, 1024)}, ${percent(said.share)}% of ${view?.crumbs.at(-1) ?? ""}`
          : view !== null
            ? `${view.folder}: ${formatSize(view.bytes, 1024)}`
            : ""}
        {view?.note != null && <span className="usage-note">{view.note}</span>}
      </p>
    </section>
  );
}
