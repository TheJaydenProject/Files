import { expect, test } from "bun:test";
import { JSDOM } from "jsdom";
import { renderToStaticMarkup } from "react-dom/server";
import { FLOATING } from "../preview/handler-cover";
import { notify, resetNotesForTests } from "./notes";
import { WindowCorner } from "./window-corner";

test("whatever the window's corner shows a person steps a preview handler aside (13A Y3)", () => {
  resetNotesForTests();
  notify("Copied 3 items.");
  let html: string;
  try {
    html = renderToStaticMarkup(<WindowCorner />);
  } finally {
    resetNotesForTests();
  }
  const { document } = new JSDOM(`<body>${html}</body>`).window;
  const corner = document.querySelector(".window-corner");
  expect(corner).not.toBeNull();
  // Every piece of text a person sees there sits in something the handler steps aside
  // for. What is there for screen readers only (a clipped pixel) isn't seen.
  const seen = [...(corner?.querySelectorAll("*") ?? [])].filter(
    (element) =>
      element.closest(".name-map-hidden") === null &&
      [...element.childNodes].some(
        (node) =>
          node.nodeType === node.TEXT_NODE && node.textContent?.trim() !== "",
      ),
  );
  expect(seen.map((element) => element.className)).toEqual(["popped-note"]);
  for (const element of seen) {
    expect(element.closest(FLOATING)).not.toBeNull();
  }
  // The status lines themselves are always there, a pixel or nothing in size: never a
  // cover, or a handler whose panel reaches the corner would stay hidden.
  for (const status of corner?.querySelectorAll('[role="status"]') ?? []) {
    expect(status.matches(FLOATING)).toBe(false);
  }
});
