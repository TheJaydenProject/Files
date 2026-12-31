import { expect, test } from "bun:test";
import { blankNotice, checkedWords, linkTitle } from "./link-model";

test("the window's title is the PC as you opened it, never the name that PC gives (K1)", () => {
  expect(linkTitle("office-pc")).toBe("office-pc (Link)");
  expect(linkTitle("abcdefghijklmnop@10.0.0.2")).toBe(
    "abcdefghijklmnop@10.0.0.2 (Link)",
  );
  expect(linkTitle("")).toBe("Link");
});

test("the details say how the other PC's key was checked", () => {
  expect(checkedWords(true)).toBe("its key gave the id you opened");
  expect(checkedWords(false)).toBe(
    "its key is the one you accepted for this address",
  );
});

test("blanking is described as it is: black screens, with what can still show (K6)", () => {
  expect(blankNotice(true)).toBe(
    "The person at that PC now sees black screens, though Start, notifications and a screen plugged in later can still show there.",
  );
  expect(blankNotice(false)).toBe("That PC's screens show again.");
});
