import { expect, test } from "bun:test";
import {
  capturesFolderChoice,
  clickRange,
  clockText,
  fileAwayItems,
  fileAwayTitle,
  gifHeader,
  gifHeightFor,
  gifWidthProblem,
  keyframeWarning,
  mp4sMadeNote,
  parseSeconds,
  secondsText,
  trimAnnouncement,
  trimHeader,
  validateTrim,
} from "./trim-model";

test("making MP4s of GIFs says what was made and which GIF was damaged", () => {
  expect(mp4sMadeNote([{ path: "C:\\P\\clip.mp4", note: null }])).toBe(
    "Made clip.mp4.",
  );
  // A GIF damaged part way: its MP4 has only the frames before the damage (A-M11).
  expect(
    mp4sMadeNote([
      { path: "C:\\P\\a.mp4", note: null },
      {
        path: "C:\\P\\b.mp4",
        note: "b.gif is damaged after frame 12, so b.mp4 has only the frames before it.",
      },
    ]),
  ).toBe(
    "Made 2 MP4s. b.gif is damaged after frame 12, so b.mp4 has only the frames before it.",
  );
});

test("a typed time is taken as typed, to the millisecond", () => {
  expect(parseSeconds("1.55")).toBe(1_550);
  expect(parseSeconds(" 2 ")).toBe(2_000);
  expect(parseSeconds("0")).toBe(0);
  expect(parseSeconds("")).toBeNull();
  expect(parseSeconds("abc")).toBeNull();
  // And a time set by a click shows as it is, not rounded to a tenth.
  expect(secondsText(1_550)).toBe("1.55");
  expect(secondsText(4_000)).toBe("4");
  expect(secondsText(4_033)).toBe("4.033");
});

test("the trim's live region speaks once for each kind of message", () => {
  const rule =
    "Start must be before the end, at least 0.1 s apart, within 0:04.0";
  expect(trimAnnouncement(null, null)).toBe("");
  expect(trimAnnouncement(rule, null)).toBe(rule);
  // The warning names the start, which changes with every keystroke; what the live
  // region says doesn't, so it is said once.
  const at = (start: string) =>
    trimAnnouncement(
      null,
      `Start at ${start} is not a key frame, so it is re-encoded.`,
    );
  expect(at("0:01.5")).toBe(at("0:01.6"));
  expect(at("0:01.5")).toBe(
    "The start is not a key frame, so the trim is re-encoded.",
  );
});

test("the GIF width's message fits what was typed", () => {
  const whole = "The width is a whole number of pixels, at least 1.";
  expect(gifWidthProblem("", 1280, 720)).toBe("Type a width.");
  expect(gifWidthProblem("0", 1280, 720)).toBe(whole);
  expect(gifWidthProblem("12.5", 1280, 720)).toBe(whole);
  expect(gifWidthProblem("5000", 1280, 720)).toBe(
    "A GIF is at most 4096 pixels a side.",
  );
  // A tall recording: its height passes 4096 before its width does.
  expect(gifWidthProblem("4000", 1000, 2000)).toBe(
    "A GIF is at most 4096 pixels a side.",
  );
  expect(gifWidthProblem("640", 1280, 720)).toBeNull();
});

test("the captures folder takes a full path, quotes and all", () => {
  const own = "C:\\Users\\me\\Pictures\\Captures";
  const full = { problem: "Type a full path, such as D:\\Shots." };
  expect(capturesFolderChoice('"D:\\Shots"', own)).toEqual({
    folder: "D:\\Shots",
  });
  expect(capturesFolderChoice("  D:/Shots  ", own)).toEqual({
    folder: "D:/Shots",
  });
  expect(capturesFolderChoice("\\\\server\\share\\Shots", own)).toEqual({
    folder: "\\\\server\\share\\Shots",
  });
  // Empty, or Files' own typed out, is Files' own: it follows a moved Pictures.
  expect(capturesFolderChoice("  ", own)).toEqual({ folder: "" });
  expect(capturesFolderChoice(`"${own}"`, own)).toEqual({ folder: "" });
  for (const relative of ["Shots", "D:Shots", "\\Shots", ".\\Shots", '""x']) {
    expect(capturesFolderChoice(relative, own)).toEqual(full);
  }
});

test("file away keeps the captures chosen as it opened, by their paths", () => {
  const source = (path: string, name: string) => ({
    path,
    name,
    isDir: false,
    modifiedMs: 1,
  });
  // Paths, not the listing's generation: a capture landing while the dialog is open
  // starts a new listing, and "Try again" must still find these.
  expect(
    fileAwayItems([
      source("C:\\P\\Captures\\2026-12\\a.png", "a.png"),
      source("C:\\P\\Captures\\2026-12\\b.mp4", "b.mp4"),
    ]),
  ).toEqual({
    kind: "paths",
    paths: [
      "C:\\P\\Captures\\2026-12\\a.png",
      "C:\\P\\Captures\\2026-12\\b.mp4",
    ],
  });
});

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
  // A field that isn't a number (empty, or letters) breaks the rule too.
  expect(validateTrim(null, 1_000, 4_000)).toBe(rule);
  expect(validateTrim(0, null, 4_000)).toBe(rule);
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
