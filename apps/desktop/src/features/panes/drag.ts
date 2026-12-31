// Drag and drop on the page's side (DESIGN Part II): Rust's drop target asks where the
// panes are when a drag of files comes over the window, the folder row under the drag is
// marked, and the drop lands in that row's folder or in the pane's.

import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import {
  commands,
  type DroppedAs,
  type DropZone,
  events,
} from "../../bindings";
import { startJob } from "../ops/jobs";
import { canMakeIn, joinPath } from "../ops/ops-actions";
import { paneOfTab } from "./active-pane";

interface Rect {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

/** The panes' lists as drop zones in device pixels, as Rust sees the window, for the
 * panes whose folder takes items. */
export function zonesOf(
  panes: readonly { rect: Rect; address: string }[],
  pixelRatio: number,
): DropZone[] {
  return panes
    .filter((pane) => canMakeIn(pane.address))
    .map(({ rect, address }) => ({
      left: rect.left * pixelRatio,
      top: rect.top * pixelRatio,
      right: rect.right * pixelRatio,
      bottom: rect.bottom * pixelRatio,
      folder: address,
    }));
}

/** Where a drop lands: in the folder row under it, else in the pane's folder. */
export function dropFolder(
  address: string,
  row: { isDir: boolean; name: string } | null,
): string {
  return row?.isDir ? joinPath(address, row.name) : address;
}

/** The pane and the row at a point Rust gives, in device pixels. */
function hitAt(x: number, y: number) {
  const ratio = window.devicePixelRatio;
  const element = document.elementFromPoint(x / ratio, y / ratio);
  return {
    pane: element?.closest<HTMLElement>(".pane") ?? null,
    row:
      element?.closest<HTMLElement>(
        ".pane-row[data-name], .pane-tile[data-name]",
      ) ?? null,
  };
}

let marked: HTMLElement | null = null;

/** Marks the folder row a drop would land in; a file row marks nothing. */
function mark(row: HTMLElement | null): void {
  const next = row?.dataset.dir === "true" ? row : null;
  if (next === marked) return;
  marked?.removeAttribute("data-drop-target");
  marked = next;
  marked?.setAttribute("data-drop-target", "true");
}

function publishZones(): void {
  const panes = [...document.querySelectorAll<HTMLElement>(".pane")].flatMap(
    (pane) => {
      const grid = pane.querySelector<HTMLElement>(".pane-grid");
      const address = pane.getAttribute("aria-label");
      return grid === null || address === null
        ? []
        : [{ rect: grid.getBoundingClientRect(), address }];
    },
  );
  void commands.dropZonesSet({
    zones: zonesOf(panes, window.devicePixelRatio),
  });
}

/** Puts the dropped `paths` where the point is: copied, moved, or shortcuts made. */
async function land(
  paths: string[],
  x: number,
  y: number,
  effect: DroppedAs,
): Promise<void> {
  const { pane, row } = hitAt(x, y);
  const address = pane?.getAttribute("aria-label") ?? null;
  if (pane === null || address === null || !canMakeIn(address)) return;
  const controls = paneOfTab(Number(pane.dataset.tab));
  const notice = (message: string) => controls?.notice(message);
  const folder = dropFolder(
    address,
    row === null
      ? null
      : { isDir: row.dataset.dir === "true", name: row.dataset.name ?? "" },
  );
  if (effect === "link") {
    const result = await commands.opsShortcuts({ paths, folder });
    if (result.status === "error") notice(result.error.message);
    else if (folder === address && result.data[0] !== undefined) {
      await controls?.reveal(result.data[0]);
    }
    return;
  }
  await startJob(
    {
      kind: "copy",
      items: { kind: "paths", paths },
      target: folder,
      mode: effect,
    },
    notice,
  );
}

/** Answers this window's drop target; returns the function that stops listening.
 * Through this window: a plain listen would land a drop in every window's panes. */
export function listenForDrags(): () => void {
  const here = getCurrentWebviewWindow();
  const stop = events.dragOverWindow(here).listen(({ payload }) => {
    switch (payload.kind) {
      case "entered":
        publishZones();
        break;
      case "moved":
        mark(hitAt(payload.x, payload.y).row);
        break;
      case "left":
        mark(null);
        break;
      case "dropped":
        mark(null);
        void land(payload.paths, payload.x, payload.y, payload.effect);
        break;
    }
  });
  return () => void stop.then((unlisten) => unlisten());
}
