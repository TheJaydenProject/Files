import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import {
  HandlerPreview,
  hostRectOf,
  isSameRect,
  oneAtATime,
  takeOwner,
  takePanel,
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

test("while it asks, the area says so and stays clear for Windows' window", () => {
  const html = renderToStaticMarkup(
    <HandlerPreview
      path="C:\\a\\report.docx"
      panel={takePanel()}
      fallback="No preview."
    />,
  );
  expect(html).toContain('class="preview-host"');
  // B-M1: words while the handler starts, under where its window will be.
  expect(html).toContain("Loading the preview…");
  expect(html).not.toContain("No preview.");
});

test("a check isn't sent while the last one is still out (13A Y2)", async () => {
  // A slow handler: each check waiting on it would hold one of the app's threads.
  let answer = () => {};
  let asked = 0;
  const check = oneAtATime(() => {
    asked += 1;
    return new Promise<void>((resolve) => {
      answer = resolve;
    });
  });
  check();
  check();
  check();
  expect(asked).toBe(1);
  answer();
  await new Promise((resolve) => setTimeout(resolve, 0));
  check();
  expect(asked).toBe(2);
});

test("each preview panel takes a number of its own (13A fix X7)", () => {
  const first = takePanel();
  expect(takePanel()).toBe(first + 1);
});
