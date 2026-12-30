import type { PdfPos } from "../../bindings";
import { type Columns, columnsOf } from "./pdf-grid";

/** pdf.js's own zoom limits. */
const MIN_SCALE = 0.1;
const MAX_SCALE = 10;

/** Where a PDF opens: its page, how far down it, its columns and its zoom. */
export interface Resume {
  page: number;
  scroll: number;
  columns: Columns;
  zoom: number | "fit";
}

function clamp(value: number, least: number, most: number): number {
  return Math.min(most, Math.max(least, value));
}

/**
 * Where to open a PDF of `pages` pages that reading.toml says was left at `saved`: kept
 * inside this document, since the file may have changed or the entry been hand-edited.
 */
export function resumeOf(saved: PdfPos | null, pages: number): Resume | null {
  if (saved === null || pages < 1) return null;
  const scroll = saved.scroll ?? 0;
  const zoom = saved.zoom;
  return {
    page: clamp(Math.round(saved.page) || 1, 1, pages),
    scroll: Number.isFinite(scroll) ? clamp(scroll, 0, 1) : 0,
    columns: columnsOf(saved.columns),
    zoom:
      typeof zoom === "number" && Number.isFinite(zoom) && zoom > 0
        ? clamp(zoom, MIN_SCALE, MAX_SCALE)
        : "fit",
  };
}

/** How far down its page the view's top is, from 0 to 1. */
export function fractionDown(
  pageTop: number,
  pageHeight: number,
  viewTop: number,
): number {
  if (!(pageHeight > 0)) return 0;
  return clamp((viewTop - pageTop) / pageHeight, 0, 1);
}

/** What reading.toml keeps for where the reader is now. */
export function positionOf(
  page: number,
  scroll: number,
  columns: Columns,
  zoom: number | "fit",
): PdfPos {
  return { page, scroll, columns, zoom };
}
