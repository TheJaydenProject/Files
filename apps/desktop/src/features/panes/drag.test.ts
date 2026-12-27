import { expect, test } from "bun:test";
import { dropFolder, zonesOf } from "./drag";

test("zones are in device pixels, for the panes whose folder takes items", () => {
  const rect = { left: 10, top: 20, right: 110, bottom: 220 };
  expect(
    zonesOf(
      [
        { rect, address: String.raw`C:\work` },
        { rect, address: "pc://This PC" },
      ],
      1.5,
    ),
  ).toEqual([
    {
      left: 15,
      top: 30,
      right: 165,
      bottom: 330,
      folder: String.raw`C:\work`,
    },
  ]);
});

test("a drop on a folder row lands in that folder, anywhere else in the pane's", () => {
  expect(dropFolder(String.raw`C:\work`, { isDir: true, name: "photos" })).toBe(
    String.raw`C:\work\photos`,
  );
  expect(dropFolder(String.raw`C:\work`, { isDir: false, name: "a.txt" })).toBe(
    String.raw`C:\work`,
  );
  expect(dropFolder("D:\\", null)).toBe("D:\\");
});
