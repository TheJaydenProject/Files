import { expect, test } from "bun:test";
import { base64ToBytes, codecOf, nalTypes } from "./decoder";

const bytes = (...values: number[]) => new Uint8Array(values);

test("NAL units are found after three- and four-byte start codes", () => {
  const au = bytes(
    0,
    0,
    0,
    1,
    0x67,
    0x4d,
    0x40,
    0x28,
    0,
    0,
    1,
    0x68,
    0xee,
    0,
    0,
    0,
    1,
    0x65,
    0x88,
  );
  expect(nalTypes(au)).toEqual([7, 8, 5]);
  expect(nalTypes(bytes(1, 2, 3))).toEqual([]);
});

test("the codec string comes from the SPS: profile, constraints, level", () => {
  // Main profile (77 = 0x4d), constraint byte 0x40, level 4.0 (40 = 0x28).
  const au = bytes(0, 0, 0, 1, 0x67, 0x4d, 0x40, 0x28, 0, 0, 0, 1, 0x65, 1);
  expect(codecOf(au)).toBe("avc1.4d4028");
  // No SPS in it: no codec to configure yet.
  expect(codecOf(bytes(0, 0, 0, 1, 0x41, 1))).toBeNull();
});

test("base64 turns back into the access unit's bytes", () => {
  expect(base64ToBytes("AAAAAWc=")).toEqual(bytes(0, 0, 0, 1, 0x67));
  expect(base64ToBytes("")).toEqual(bytes());
});
