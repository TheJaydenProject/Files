import { expect, test } from "bun:test";
import { keepStripThumbs, pictureAfter, stripRange } from "./viewer-model";

test("previous and next stop at the folder's ends; Home and End go there", () => {
  expect(pictureAfter(0, 5, "previous")).toBe(0);
  expect(pictureAfter(4, 5, "next")).toBe(4);
  expect(pictureAfter(2, 5, "next")).toBe(3);
  expect(pictureAfter(2, 5, "first")).toBe(0);
  expect(pictureAfter(2, 5, "last")).toBe(4);
  expect(pictureAfter(0, 0, "last")).toBe(0);
});

test("the strip shows the pictures around the one in front, within the folder", () => {
  expect(stripRange(50, 100)).toEqual([38, 63]);
  expect(stripRange(0, 100)).toEqual([0, 25]);
  expect(stripRange(99, 100)).toEqual([75, 100]);
  expect(stripRange(2, 5)).toEqual([0, 5]);
});

test("the strip keeps the links of the pictures it shows, so one coming back gets a fresh one", () => {
  const thumbs = new Map([
    ["a.jpg", "link-a"],
    ["b.jpg", "link-b"],
    ["c.jpg", "link-c"],
  ]);
  expect([...keepStripThumbs(thumbs, ["b.jpg", "c.jpg", "d.jpg"])]).toEqual([
    ["b.jpg", "link-b"],
    ["c.jpg", "link-c"],
  ]);
  // Nothing left the strip: the same map, so nothing renders again.
  expect(keepStripThumbs(thumbs, ["a.jpg", "b.jpg", "c.jpg"])).toBe(thumbs);
});
