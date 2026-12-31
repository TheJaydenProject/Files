import { expect, test } from "bun:test";
import {
  base64ToBytes,
  codecOf,
  fitsCanvas,
  keepsUnit,
  MOST_WAITING,
  nalTypes,
  StreamDecoder,
} from "./decoder";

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

test("a picture larger than 8K isn't painted (K12)", () => {
  expect(fitsCanvas(1920, 1080)).toBe(true);
  expect(fitsCanvas(7680, 4320)).toBe(true);
  expect(fitsCanvas(7681, 4320)).toBe(false);
  expect(fitsCanvas(64, 100_000)).toBe(false);
});

test("with too many units waiting for the decoder, video waits for the next key frame (K12)", () => {
  const calm = { keep: true, isDropping: false };
  expect(keepsUnit(2, false, false)).toEqual(calm);
  expect(keepsUnit(MOST_WAITING + 1, false, false)).toEqual({
    keep: false,
    isDropping: true,
  });
  // Even a key frame waits while the decoder is that far behind.
  expect(keepsUnit(MOST_WAITING + 1, true, true).keep).toBe(false);
  // Caught up, a delta frame still waits: it needs the frames dropped.
  expect(keepsUnit(0, false, true)).toEqual({ keep: false, isDropping: true });
  expect(keepsUnit(0, true, true)).toEqual(calm);
});

test("the decoder counts the units it took, for Files to know how far behind it is (R7)", () => {
  const decoder = new StreamDecoder(
    {} as HTMLCanvasElement,
    () => {},
    () => {},
  );
  // No key frame yet: these are dropped, but taken all the same.
  decoder.push(bytes(0, 0, 0, 1, 0x41, 1), false, 1);
  decoder.push(bytes(0, 0, 0, 1, 0x41, 2), false, 2);
  expect(decoder.takeStats(1000).handled).toBe(2);
  expect(decoder.takeStats(1000).handled).toBe(0);
});

test("base64 turns back into the access unit's bytes", () => {
  expect(base64ToBytes("AAAAAWc=")).toEqual(bytes(0, 0, 0, 1, 0x67));
  expect(base64ToBytes("")).toEqual(bytes());
});
