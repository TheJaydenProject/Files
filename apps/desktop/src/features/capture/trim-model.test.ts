import { expect, test } from "bun:test";
import {
  clickRange,
  clockText,
  fileAwayTitle,
  gifHeader,
  gifHeightFor,
  keyframeWarning,
  trimHeader,
  validateTrim,
} from "./trim-model";

test("times read as Rust writes them", () => {
  expect(clockText(0)).toBe("0:00.0");
  expect(clockText(4_000)).toBe("0:04.0");
  expect(clockText(62_450)).toBe("1:02.5");
  expect(clockText(750_500)).toBe("12:30.5");
  expect(clockText(3_723_400)).toBe("1:02:03.4");
});

test("validateTrim rules", () => {
  const rule =
    "Start must be before the end, at least 0.1 s apart, within 0:04.0";
  expect(validateTrim(3_000, 1_000, 4_000)).toBe(rule);
  expect(validateTrim(1_000, 1_050, 4_000)).toBe(rule);
  expect(validateTrim(1_000, 5_000, 4_000)).toBe(rule);
  expect(validateTrim(-100, 1_000, 4_000)).toBe(rule);
  expect(validateTrim(1_000, 1_100, 4_000)).toBeNull();
  expect(validateTrim(0, 4_000, 4_000)).toBeNull();
});

test("the header says what is trimmed, in Part II's words", () => {
  expect(trimHeader("clip.mp4", 1_000, 3_500, 1280, 720)).toBe(
    "Trimming clip.mp4, 0:01.0 to 0:03.5 · 0:02.5 · 1280 × 720",
  );
});

test("a start between key frames warns that it is re-encoded", () => {
  const keys = [0, 1_000, 2_000];
  expect(keyframeWarning(1_000, keys)).toBeNull();
  expect(keyframeWarning(1_001, keys)).toBeNull();
  expect(keyframeWarning(1_500, keys)).toBe(
    "Start at 0:01.5 is not a key frame, so it is re-encoded.",
  );
});

test("click picks the start, Shift+click the end of that stretch", () => {
  const keys = [0, 1_000, 2_000, 3_000];
  const whole = { startMs: 0, endMs: 4_000 };
  expect(clickRange(whole, keys, 4_000, 1, false)).toEqual({
    startMs: 1_000,
    endMs: 4_000,
  });
  // Shift: up to where that key frame's stretch ends (the next one, or the end).
  expect(clickRange(whole, keys, 4_000, 1, true)).toEqual({
    startMs: 0,
    endMs: 2_000,
  });
  expect(clickRange(whole, keys, 4_000, 3, true)).toEqual({
    startMs: 0,
    endMs: 4_000,
  });
});

test("the file-away dialog counts its captures", () => {
  expect(fileAwayTitle(1)).toBe("File away 1 capture");
  expect(fileAwayTitle(3)).toBe("File away 3 captures");
});

test("the GIF keeps the recording's shape", () => {
  expect(gifHeightFor(1280, 720, 640)).toBe(360);
  expect(gifHeightFor(1280, 720, 1)).toBe(1);
  expect(gifHeader("clip.mp4", 640, 360, 15)).toBe(
    "Making a GIF of clip.mp4, 640 × 360, 15 fps",
  );
});
