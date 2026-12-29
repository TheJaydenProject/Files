import { expect, test } from "bun:test";
import { VIEWS, viewLayout, viewOf } from "./views";

test("the seven views, in Part II's key order, as state.toml spells them", () => {
  expect(VIEWS.map((v) => [v.id, v.key])).toEqual([
    ["details", "Ctrl+Shift+1"],
    ["thumbnails", "Ctrl+Shift+2"],
    ["detailsThumbs", "Ctrl+Shift+3"],
    ["tiles", "Ctrl+Shift+4"],
    ["large", "Ctrl+Shift+5"],
    ["small", "Ctrl+Shift+6"],
    ["list", "Ctrl+Shift+7"],
  ]);
});

test("a view state.toml doesn't know is shown as details", () => {
  expect(viewOf("tiles")).toBe("tiles");
  expect(viewOf("filmstrip")).toBe("details");
});

test("icon views show 128 px thumbnails at 100%, and grow with the zoom", () => {
  expect(viewLayout("thumbnails", 100).icon).toBe(128);
  expect(viewLayout("thumbnails", 200).icon).toBe(256);
  expect(viewLayout("large", 100).icon).toBe(96);
  expect(viewLayout("small", 100).icon).toBe(16);
  expect(viewLayout("details", 150).icon).toBe(24);
});

test("details views are rows; List flows in columns; the rest in rows of cells", () => {
  expect(viewLayout("details", 100).kind).toBe("rows");
  expect(viewLayout("detailsThumbs", 100).kind).toBe("rows");
  expect(viewLayout("list", 100)).toMatchObject({
    kind: "cells",
    flow: "columns",
  });
  expect(viewLayout("tiles", 100)).toMatchObject({
    kind: "cells",
    flow: "rows",
  });
  // A cell is never smaller than its picture.
  for (const v of VIEWS) {
    const layout = viewLayout(v.id, 300);
    expect(layout.cell.w).toBeGreaterThanOrEqual(layout.icon);
    expect(layout.cell.h).toBeGreaterThanOrEqual(layout.icon);
  }
});
