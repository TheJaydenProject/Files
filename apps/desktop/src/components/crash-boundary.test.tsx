import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { CrashBoundary } from "./crash-boundary";

test("a crashed page gives way to a notice and the window's exit questions", () => {
  // Review B-15: with no boundary, an uncaught render error emptied the window, and
  // with a job running only the tray's Exit could close it.
  expect(CrashBoundary.getDerivedStateFromError()).toEqual({
    hasCrashed: true,
  });
  const boundary = new CrashBoundary({
    children: <p>the page</p>,
    fallback: <span>exit questions</span>,
  });
  expect(renderToStaticMarkup(boundary.render())).toBe("<p>the page</p>");
  boundary.state = { hasCrashed: true };
  const crashed = renderToStaticMarkup(boundary.render());
  expect(crashed).toContain("Files hit a problem in this window.");
  expect(crashed).toContain("<span>exit questions</span>");
  expect(crashed).not.toContain("the page");
});

test("a crashed editor says closing it keeps its unsaved text", () => {
  // Review W2: the editor's close now keeps the text of a page that can't answer.
  const boundary = new CrashBoundary({
    children: <p>the editor</p>,
    fallback: null,
    note: "Closing it keeps a copy of its unsaved text, which Files offers the next time it starts.",
  });
  boundary.state = { hasCrashed: true };
  expect(renderToStaticMarkup(boundary.render())).toContain(
    "Closing it keeps a copy of its unsaved text, which Files offers the next time it starts.",
  );
});
