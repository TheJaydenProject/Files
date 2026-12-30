import { expect, test } from "bun:test";
import { formatDate } from "../../lib/format-date";
import { formatSize } from "../../lib/format-size";
import {
  binColumns,
  booksColumns,
  fitWidth,
  gridTemplate,
  percentText,
  searchColumns,
  shownColumns,
  sortFieldOf,
  valueText,
} from "./columns";

const ids = (columns: readonly { id: string }[]) => columns.map((c) => c.id);

test("a folder tab shows its columns in Part II's places; This PC its drive columns", () => {
  expect(
    ids(shownColumns(["name", "size", "type", "modified", "attr"], false)),
  ).toEqual(["size", "type", "modified", "attr"]);
  expect(
    ids(shownColumns(["attr", "dims", "name", "git", "size"], false)),
  ).toEqual(["git", "size", "attr", "dims"]);
  expect(
    ids(shownColumns(["name", "size", "type", "modified", "attr"], true)),
  ).toEqual(["size", "type", "free", "full", "fs"]);
  // Books columns and ids no column has never show in a folder.
  expect(ids(shownColumns(["title", "nope", "size"], false))).toEqual(["size"]);
  // The Folder column is a search's own.
  expect(ids(shownColumns(["folder", "size"], false))).toEqual(["size"]);
});

test("the Recycle Bin shows Name, Original location, Date deleted and Size, each sortable", () => {
  expect(ids(binColumns())).toEqual(["origin", "deleted", "size"]);
  // The Books shelf: Progress, Server, Title and Author, in Part II's places.
  expect(ids(booksColumns())).toEqual([
    "progress",
    "server",
    "title",
    "author",
  ]);
  // The bin's columns are its own.
  expect(ids(shownColumns(["origin", "deleted", "size"], false))).toEqual([
    "size",
  ]);
  // Where it was sorts as a search's Folder does; when it went, by the date the bin
  // keeps where a folder keeps its Created date.
  expect(["origin", "deleted"].map(sortFieldOf)).toEqual(["folder", "created"]);
});

test("search results show Part II's reduced set: Name, Folder, Size, Modified", () => {
  expect(ids(searchColumns(false))).toEqual(["folder", "size", "modified"]);
  // A contents search adds what each file matched.
  expect(ids(searchColumns(true))).toEqual([
    "folder",
    "match",
    "size",
    "modified",
  ]);
});

test("the name takes the room left; each column up to its width, fitted or not", () => {
  const columns = shownColumns(["size", "type"], false);
  expect(gridTemplate(columns, {})).toBe(
    "minmax(120px, 1fr) minmax(43px, 72px) minmax(90px, 150px)",
  );
  expect(gridTemplate(columns, { size: 100 })).toBe(
    "minmax(120px, 1fr) minmax(60px, 100px) minmax(90px, 150px)",
  );
});

test("cells read as the details view shows them", () => {
  const now = Date.UTC(2026, 11, 29, 12);
  expect(valueText({ kind: "amount", bytes: 2048 }, now)).toBe(
    formatSize(2048, 1024),
  );
  expect(valueText({ kind: "date", ms: now - 3_600_000 }, now)).toBe(
    formatDate(now - 3_600_000, now, "relative"),
  );
  expect(valueText({ kind: "dims", width: 640, height: 480 }, now)).toBe(
    "640 x 480",
  );
  expect(valueText({ kind: "badge", badge: "untracked" }, now)).toBe("?");
  expect(valueText({ kind: "text", text: "RHA" }, now)).toBe("RHA");
  expect(valueText({ kind: "percent", percent: 42 }, now)).toBe("42% full");
  // A book's progress is how far it's read, not how full it is.
  expect(percentText("progress", 42)).toBe("42% read");
  expect(percentText("full", 42)).toBe("42% full");
  expect(valueText({ kind: "none" }, now)).toBe("");
  expect(valueText(undefined, now)).toBe("");
});

test("a column's header sorts by its field; columns without an order don't sort", () => {
  expect(
    [
      "size",
      "type",
      "modified",
      "created",
      "accessed",
      "ext",
      "folder",
      "attr",
      "dims",
      "path",
    ].map(sortFieldOf),
  ).toEqual([
    "size",
    "type",
    "modified",
    "created",
    "accessed",
    "extension",
    "folder",
    null,
    null,
    null,
  ]);
});

test("the Books shelf sorts by its Title, Author, Progress and Server headers", () => {
  expect(["title", "author", "progress", "server"].map(sortFieldOf)).toEqual([
    "title",
    "author",
    "progress",
    "server",
  ]);
});

test("a column fits its widest text, between 40 and 600 pixels", () => {
  const measure = (text: string) => text.length * 7;
  expect(fitWidth(["Size", "1.23 MB", "12 KB"], measure)).toBe(7 * 7 + 24);
  expect(fitWidth([], measure)).toBe(40);
  expect(fitWidth(["x".repeat(500)], measure)).toBe(600);
});
