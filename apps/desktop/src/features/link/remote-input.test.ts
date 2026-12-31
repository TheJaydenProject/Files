import { expect, test } from "bun:test";
import {
  fitRect,
  mouseButton,
  scanCodeOf,
  toRemote,
  wheelDelta,
} from "./remote-input";

test("a fitted picture is centred in its box, as large as its shape allows", () => {
  // A 16:9 screen in a square box: bars above and below.
  expect(
    fitRect({ left: 0, top: 0, width: 1000, height: 1000 }, 1920, 1080),
  ).toEqual({ left: 0, top: 218.75, width: 1000, height: 562.5 });
  // A tall box keeps the width; a wide one keeps the height.
  expect(
    fitRect({ left: 10, top: 20, width: 3840, height: 1080 }, 1920, 1080),
  ).toEqual({ left: 970, top: 20, width: 1920, height: 1080 });
  // Nothing shown yet: the whole box.
  expect(fitRect({ left: 0, top: 0, width: 50, height: 40 }, 0, 0)).toEqual({
    left: 0,
    top: 0,
    width: 50,
    height: 40,
  });
});

test("keys go by where they are on the keyboard, as set-1 scan codes", () => {
  expect(scanCodeOf("KeyA")).toEqual({ scan: 0x1e, extended: false });
  expect(scanCodeOf("Digit1")).toEqual({ scan: 0x02, extended: false });
  expect(scanCodeOf("Enter")).toEqual({ scan: 0x1c, extended: false });
  expect(scanCodeOf("NumpadEnter")).toEqual({ scan: 0x1c, extended: true });
  expect(scanCodeOf("ControlRight")).toEqual({ scan: 0x1d, extended: true });
  expect(scanCodeOf("ArrowLeft")).toEqual({ scan: 0x4b, extended: true });
  expect(scanCodeOf("Delete")).toEqual({ scan: 0x53, extended: true });
  expect(scanCodeOf("F12")).toEqual({ scan: 0x58, extended: false });
  expect(scanCodeOf("MetaLeft")).toEqual({ scan: 0x5b, extended: true });
  expect(scanCodeOf("NoSuchKey")).toBeNull();
});

test("a point on the picture becomes 0 to 65535 across the remote screen", () => {
  const picture = { left: 100, top: 50, width: 960, height: 540 };
  expect(toRemote({ x: 100, y: 50 }, picture)).toEqual({ x: 0, y: 0 });
  expect(toRemote({ x: 1060, y: 590 }, picture)).toEqual({
    x: 65535,
    y: 65535,
  });
  expect(toRemote({ x: 580, y: 320 }, picture)).toEqual({
    x: 32768,
    y: 32768,
  });
  // Off the picture: held to its edge.
  expect(toRemote({ x: 0, y: 9999 }, picture)).toEqual({ x: 0, y: 65535 });
});

test("the wheel turns 120 a notch, away from you positive", () => {
  // Pixels (Chromium's 100 a notch), lines (3 a notch) and pages.
  expect(wheelDelta({ deltaY: 100, deltaX: 0, deltaMode: 0 })).toEqual({
    delta: -120,
    horizontal: false,
  });
  expect(wheelDelta({ deltaY: -3, deltaX: 0, deltaMode: 1 })).toEqual({
    delta: 120,
    horizontal: false,
  });
  expect(wheelDelta({ deltaY: 0, deltaX: 100, deltaMode: 0 })).toEqual({
    delta: 120,
    horizontal: true,
  });
  expect(wheelDelta({ deltaY: 0, deltaX: 0, deltaMode: 0 })).toBeNull();
});

test("mouse buttons by their number", () => {
  expect(mouseButton(0)).toBe("left");
  expect(mouseButton(1)).toBe("middle");
  expect(mouseButton(2)).toBe("right");
  expect(mouseButton(3)).toBe("back");
  expect(mouseButton(4)).toBe("forward");
  expect(mouseButton(5)).toBeNull();
});
