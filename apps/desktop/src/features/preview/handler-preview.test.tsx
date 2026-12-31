import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import {
  HandlerPreview,
  hostRectOf,
  isSameRect,
  takeOwner,
} from "./handler-preview";

test("each showing takes a number of its own", () => {
  const first = takeOwner();
  expect(takeOwner()).toBe(first + 1);
});

test("the handler's area is measured in the window's own pixels (B-26)", () => {
  // At 150 % the page's 100 px are the window's 150.
  expect(
    hostRectOf({ left: 10.2, top: 40, width: 300, height: 200.4 }, 1.5),
  ).toEqual({ x: 15, y: 60, width: 450, height: 301 });
  expect(
    isSameRect(
      { x: 1, y: 2, width: 3, height: 4 },
      { x: 1, y: 2, width: 3, height: 4 },
    ),
  ).toBe(true);
  expect(
    isSameRect(
      { x: 1, y: 2, width: 3, height: 4 },
      { x: 1, y: 2, width: 3, height: 5 },
    ),
  ).toBe(false);
});

test("while it asks, the area stays empty for Windows' window to cover", () => {
  const html = renderToStaticMarkup(
    <HandlerPreview path="C:\\a\\report.docx" fallback="No preview." />,
  );
  expect(html).toContain('class="preview-host"');
  expect(html).not.toContain("No preview.");
});
