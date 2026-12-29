import { expect, test } from "bun:test";
import { thumbUrl } from "./thumb-url";

test("a thumbnail URL names the window, tab, listing and entry", () => {
  // The same URL the Rust side reads in protocols.rs's tests.
  expect(thumbUrl("files-2", 3, 17, 42, 256, 1700000000000)).toBe(
    "http://files-thumb.localhost/files-2/3/17/42?size=256&m=1700000000000",
  );
});
