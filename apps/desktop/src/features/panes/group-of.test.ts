import { expect, test } from "bun:test";
import { groupOf } from "./group-of";

test("state.toml's group reads as a grouping; anything else is no groups", () => {
  expect(groupOf("size")).toBe("size");
  expect(groupOf("modified")).toBe("modified");
  expect(groupOf("none")).toBe("none");
  expect(groupOf("git")).toBe("git");
  expect(groupOf("Size")).toBe("none");
  expect(groupOf("checksum")).toBe("none");
});
