import { expect, test } from "bun:test";
import { groupedFingerprint } from "./fingerprint";

test("a fingerprint reads in groups of four", () => {
  expect(groupedFingerprint("ABCDEFGHIJKLMNOPQRSTUVWXYZ234567")).toBe(
    "ABCD EFGH IJKL MNOP QRST UVWX YZ23 4567",
  );
  expect(groupedFingerprint("ABCDEF")).toBe("ABCD EF");
  expect(groupedFingerprint("")).toBe("");
});
