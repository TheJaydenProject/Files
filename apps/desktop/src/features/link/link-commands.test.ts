import { expect, test } from "bun:test";
import { toolbarPressed } from "./link-commands";

test("the toolbar's pressed buttons follow the window's own state (K16)", () => {
  const view = { fits: true, isFullScreen: false, showsDetails: true };
  expect(toolbarPressed("link.fit", view)).toBe(true);
  expect(toolbarPressed("link.real-pixels", view)).toBe(false);
  expect(toolbarPressed("link.details", view)).toBe(true);
  expect(toolbarPressed("link.full-screen", view)).toBe(false);
  expect(toolbarPressed("link.real-pixels", { ...view, fits: false })).toBe(
    true,
  );
  expect(
    toolbarPressed("link.full-screen", { ...view, isFullScreen: true }),
  ).toBe(true);
  expect(toolbarPressed("link.other", view)).toBe(false);
});
