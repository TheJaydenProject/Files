import { useState } from "react";
import type { Row_Serialize } from "../../../bindings";
import { windowLabel } from "../../../lib/window-label";
import { iconUrl } from "../icon-url";
import { thumbUrl } from "../thumb-url";

/** The tab and listing a row belongs to: what its thumbnail URL is named by. */
export interface ThumbSource {
  tab: number;
  generation: number;
}

/** The shell's largest icons (SHIL_JUMBO); bigger ones would only be scaled up. */
const ICON_MAX = 256;

/**
 * The thumbnail size to ask for, in screen pixels, in steps of 32 so nearby sizes share
 * Files' cache (DESIGN 8.5 keys it by size).
 */
export function thumbPixels(cssSize: number, dpr: number): number {
  return Math.min(1024, Math.max(32, Math.ceil((cssSize * dpr) / 32) * 32));
}

/**
 * A row's picture, `size` CSS pixels square: its type's icon, and in the thumbnail views
 * the file's thumbnail over it once it has loaded. A file with no thumbnail keeps the
 * icon. The parent keys it by row and listing, so its state never carries over.
 */
export function Picture({
  row,
  folder,
  size,
  thumbs,
}: {
  row: Row_Serialize;
  folder: string;
  size: number;
  thumbs: ThumbSource | null;
}) {
  const [thumb, setThumb] = useState<"loading" | "shown" | "none">("loading");
  const dpr = window.devicePixelRatio;
  const hasThumb = thumbs !== null && !row.isDir && !row.drive;
  return (
    <span className="pane-picture" style={{ width: size, height: size }}>
      {thumb !== "shown" && (
        <img
          className="pane-picture-icon"
          src={iconUrl(row, folder, Math.round(Math.min(size, ICON_MAX) * dpr))}
          alt=""
          draggable={false}
        />
      )}
      {hasThumb && thumb !== "none" && (
        <img
          className="pane-picture-thumb"
          data-shown={thumb === "shown"}
          src={thumbUrl(
            windowLabel(),
            thumbs.tab,
            thumbs.generation,
            row.id,
            thumbPixels(size, dpr),
            row.modifiedMs,
          )}
          alt=""
          draggable={false}
          onLoad={() => setThumb("shown")}
          onError={() => setThumb("none")}
        />
      )}
    </span>
  );
}
