import { expect, test } from "bun:test";
import { restoredWords } from "./bin-model";

test("Restore says how many went back, and why any stayed", () => {
  expect(restoredWords(1, [])).toBe("Restored 1 item.");
  expect(restoredWords(3, [])).toBe("Restored 3 items.");
  const stayed = "“a.txt” stays in the Recycle Bin: C:\\x\\a.txt is there now.";
  expect(restoredWords(2, [stayed])).toBe(`Restored 2 items. ${stayed}`);
  expect(restoredWords(0, [stayed, stayed])).toBe(`${stayed} ${stayed}`);
});
