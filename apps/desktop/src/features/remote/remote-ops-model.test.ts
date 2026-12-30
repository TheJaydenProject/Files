import { expect, test } from "bun:test";
import {
  LOCAL_ONLY_WORDS,
  otherPaneRoute,
  REMOTE_NO_BIN,
} from "./remote-ops-model";

test("F7 and F8 copy between a server and this PC as jobs", () => {
  expect(otherPaneRoute("C:\\a", "D:\\b", "copy")).toEqual({ kind: "local" });
  expect(otherPaneRoute("ssh://me@box.lan/srv", "C:\\x", "move")).toEqual({
    kind: "download",
  });
  expect(
    otherPaneRoute("C:\\x", "https://dav.example.com/docs", "copy"),
  ).toEqual({ kind: "upload" });
});

test("F7 between two servers, or into no folder, says so", () => {
  const between = otherPaneRoute(
    "ssh://me@a.lan/x",
    "https://dav.example.com/y",
    "copy",
  );
  expect(between.kind).toBe("refused");
  if (between.kind === "refused") expect(between.words).toContain("this PC");
  expect(otherPaneRoute("ssh://me@box.lan/srv", null, "copy")).toEqual({
    kind: "refused",
    words: "The other pane shows no folder to copy into.",
  });
});

test("the words for this PC's commands name what works on a server", () => {
  for (const key of ["F7", "F8", "F2", "Del"]) {
    expect(LOCAL_ONLY_WORDS).toContain(key);
  }
  // Del in a server's folder always asks, saying there is no bin.
  expect(REMOTE_NO_BIN).toBe("a server has no recycle bin");
});
