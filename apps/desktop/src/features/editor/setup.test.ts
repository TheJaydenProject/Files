import { expect, test } from "bun:test";
import { indentLabel, parseListchars, wrapsFor } from "./setup";

test("listchars gives the characters for tabs and trailing spaces", () => {
  expect(parseListchars("tab:→ ,trail:·")).toEqual({ tab: "→", trail: "·" });
  expect(parseListchars("trail:-")).toEqual({ tab: null, trail: "-" });
  expect(parseListchars("")).toEqual({ tab: null, trail: null });
  // vim's escaped comma inside a value is a comma.
  expect(parseListchars("tab:>-,trail:\\,")).toEqual({ tab: ">", trail: "," });
});

test("the indent reads as the status line shows it", () => {
  expect(indentLabel({ expandtab: true, shiftwidth: 4 }, null)).toBe(
    "4 spaces",
  );
  expect(indentLabel({ expandtab: false, shiftwidth: 4 }, null)).toBe("Tabs");
  // A file's own indent, found when it opened, wins.
  expect(indentLabel({ expandtab: true, shiftwidth: 4 }, "  ")).toBe(
    "2 spaces",
  );
  expect(indentLabel({ expandtab: true, shiftwidth: 4 }, "\t")).toBe("Tabs");
  expect(indentLabel({ expandtab: true, shiftwidth: 1 }, null)).toBe("1 space");
});

test("Markdown wraps by wrap_prose, every other file by wrap", () => {
  const settings = { wrap: false, wrap_prose: true };
  expect(wrapsFor(settings, "markdown")).toBe(true);
  expect(wrapsFor(settings, "rust")).toBe(false);
  expect(wrapsFor({ wrap: true, wrap_prose: false }, "json")).toBe(true);
});
