import { expect, test } from "bun:test";
import {
  LOCAL_ONLY_WORDS,
  otherPaneRoute,
  REMOTE_NO_BIN,
  refreshShowing,
} from "./remote-ops-model";

test("a job's end reads again the panes showing its folders, not the active one", () => {
  // Review G23: the server pane a move emptied, and the folder here that gained files,
  // wherever the focus went meanwhile.
  const refreshed: string[] = [];
  const pane = (address: string) => ({
    address: () => address,
    refresh: () => refreshed.push(address),
  });
  const panes = [
    pane("ssh://me@box.lan/srv"),
    pane("C:\\Work\\"),
    pane("C:\\Elsewhere"),
    pane("ssh://me@box.lan/SRV"),
  ];
  const count = refreshShowing(["ssh://me@box.lan/srv", "c:\\work"], panes);
  expect(refreshed).toEqual(["ssh://me@box.lan/srv", "C:\\Work\\"]);
  expect(count).toBe(2);
  expect(refreshShowing([], panes)).toBe(0);
});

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
