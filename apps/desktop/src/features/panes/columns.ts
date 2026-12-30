import { COLUMNS, type ColumnValue, type SortField } from "../../bindings";
import { formatDate } from "../../lib/format-date";
import { formatSize } from "../../lib/format-size";
import { gitLook } from "./git-badge";

/** One of Part II's columns, as bindings.ts carries Rust's table (DESIGN Part II). */
export type ColumnDef = (typeof COLUMNS)[number];

/** The name takes whatever room the other columns leave, but never under 120 px. */
const NAME_COLUMN = "minmax(120px, 1fr)";

/** Room for a cell's padding either side, and for the sort arrow in its header. */
const FIT_PADDING = 24;
const FIT_MIN = 40;
const FIT_MAX = 600;

/** The columns whose header sorts, with the field each sorts by (Part II). */
const SORTS: Readonly<Record<string, SortField>> = {
  size: "size",
  type: "type",
  modified: "modified",
  created: "created",
  accessed: "accessed",
  ext: "extension",
  folder: "folder",
  // The Recycle Bin keeps where an item was as a search keeps a result's folder, and when
  // it went where a folder keeps its Created date.
  origin: "folder",
  deleted: "created",
  // The Books shelf's columns, as Part II has them sort.
  title: "title",
  author: "author",
  progress: "progress",
  server: "server",
};

/**
 * The columns shown after the name, in Part II's places: the tab's own in a folder, the
 * drive columns in This PC.
 */
export function shownColumns(
  tabColumns: readonly string[],
  isPc: boolean,
): ColumnDef[] {
  const chosen = new Set(tabColumns);
  return COLUMNS.filter((c) =>
    isPc
      ? c.places === "pc" || c.places === "foldersAndPc"
      : (c.places === "folders" || c.places === "foldersAndPc") &&
        chosen.has(c.id),
  ).sort((a, b) => a.place - b.place);
}

/** What a search pane shows after the name (Part II): Folder, Size, Modified. */
const SEARCH_COLUMNS = new Set(["folder", "size", "modified"]);

/**
 * A search's results' columns after the name, whatever the tab's own are; a contents
 * search's add each file's first match.
 */
export function searchColumns(isContents: boolean): ColumnDef[] {
  return COLUMNS.filter(
    (c) => SEARCH_COLUMNS.has(c.id) || (isContents && c.id === "match"),
  ).sort((a, b) => a.place - b.place);
}

/** A bar's words: how full a drive is, or how far a book is read. */
export function percentText(columnId: string, percent: number): string {
  return columnId === "progress" ? `${percent}% read` : `${percent}% full`;
}

/** The Books shelf's columns after the name: Progress, Server, Title and Author. */
export function booksColumns(): ColumnDef[] {
  return COLUMNS.filter((c) => c.places === "books").sort(
    (a, b) => a.place - b.place,
  );
}

/** The Recycle Bin's columns after the name (B-17): Original location, Date deleted, Size. */
export function binColumns(): ColumnDef[] {
  return COLUMNS.filter((c) => c.places === "bin" || c.id === "size").sort(
    (a, b) => a.place - b.place,
  );
}

/**
 * The grid's columns: the name, then each column at its width (a fitted one at the width
 * it was fitted to), shrinking to 60% of it before the name goes under 120 px.
 */
export function gridTemplate(
  columns: readonly ColumnDef[],
  widths: Readonly<Record<string, number>>,
): string {
  const each = columns.map((c) => {
    const width = widths[c.id] ?? c.width;
    return `minmax(${Math.max(FIT_MIN, Math.round(width * 0.6))}px, ${width}px)`;
  });
  return [NAME_COLUMN, ...each].join(" ");
}

/** A cell as the details view shows it; "" for nothing (a folder's size, no picture). */
export function valueText(
  value: ColumnValue | undefined,
  nowMs: number,
): string {
  switch (value?.kind) {
    case "text":
      return value.text;
    case "amount":
      return formatSize(value.bytes, 1024);
    case "date":
      return formatDate(value.ms, nowMs, "relative");
    case "dims":
      return `${value.width} x ${value.height}`;
    case "percent":
      return `${value.percent}% full`;
    // The Git column's mark, as its cell shows it.
    case "badge":
      return gitLook(value.badge).mark;
    default:
      return "";
  }
}

/** The field a column's header sorts by; null for a column with no order. */
export function sortFieldOf(columnId: string): SortField | null {
  return SORTS[columnId] ?? null;
}

/** "Size column to fit": the widest text measured, plus padding, within bounds. */
export function fitWidth(
  texts: readonly string[],
  measure: (text: string) => number,
): number {
  const widest = Math.max(0, ...texts.map(measure));
  return Math.min(FIT_MAX, Math.max(FIT_MIN, Math.ceil(widest) + FIT_PADDING));
}
