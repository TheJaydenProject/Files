// The viewer's keyboard and mouse as the host takes them (DESIGN 7.9): keys by where they
// are on the keyboard (set-1 scan codes), the pointer as 0 to 65535 across the remote
// screen, and the wheel in Windows' 120 a notch.
import type { ScanKey } from "./combos";

/** KeyboardEvent.code (the key's place, whatever the layout) to its scan code. */
const PLAIN: Readonly<Record<string, number>> = {
  Escape: 0x01,
  Digit1: 0x02,
  Digit2: 0x03,
  Digit3: 0x04,
  Digit4: 0x05,
  Digit5: 0x06,
  Digit6: 0x07,
  Digit7: 0x08,
  Digit8: 0x09,
  Digit9: 0x0a,
  Digit0: 0x0b,
  Minus: 0x0c,
  Equal: 0x0d,
  Backspace: 0x0e,
  Tab: 0x0f,
  KeyQ: 0x10,
  KeyW: 0x11,
  KeyE: 0x12,
  KeyR: 0x13,
  KeyT: 0x14,
  KeyY: 0x15,
  KeyU: 0x16,
  KeyI: 0x17,
  KeyO: 0x18,
  KeyP: 0x19,
  BracketLeft: 0x1a,
  BracketRight: 0x1b,
  Enter: 0x1c,
  ControlLeft: 0x1d,
  KeyA: 0x1e,
  KeyS: 0x1f,
  KeyD: 0x20,
  KeyF: 0x21,
  KeyG: 0x22,
  KeyH: 0x23,
  KeyJ: 0x24,
  KeyK: 0x25,
  KeyL: 0x26,
  Semicolon: 0x27,
  Quote: 0x28,
  Backquote: 0x29,
  ShiftLeft: 0x2a,
  Backslash: 0x2b,
  KeyZ: 0x2c,
  KeyX: 0x2d,
  KeyC: 0x2e,
  KeyV: 0x2f,
  KeyB: 0x30,
  KeyN: 0x31,
  KeyM: 0x32,
  Comma: 0x33,
  Period: 0x34,
  Slash: 0x35,
  ShiftRight: 0x36,
  NumpadMultiply: 0x37,
  AltLeft: 0x38,
  Space: 0x39,
  CapsLock: 0x3a,
  F1: 0x3b,
  F2: 0x3c,
  F3: 0x3d,
  F4: 0x3e,
  F5: 0x3f,
  F6: 0x40,
  F7: 0x41,
  F8: 0x42,
  F9: 0x43,
  F10: 0x44,
  ScrollLock: 0x46,
  Numpad7: 0x47,
  Numpad8: 0x48,
  Numpad9: 0x49,
  NumpadSubtract: 0x4a,
  Numpad4: 0x4b,
  Numpad5: 0x4c,
  Numpad6: 0x4d,
  NumpadAdd: 0x4e,
  Numpad1: 0x4f,
  Numpad2: 0x50,
  Numpad3: 0x51,
  Numpad0: 0x52,
  NumpadDecimal: 0x53,
  IntlBackslash: 0x56,
  F11: 0x57,
  F12: 0x58,
};

/** The extended (E0) keys. */
const EXTENDED: Readonly<Record<string, number>> = {
  NumpadEnter: 0x1c,
  ControlRight: 0x1d,
  NumpadDivide: 0x35,
  PrintScreen: 0x37,
  AltRight: 0x38,
  NumLock: 0x45,
  Home: 0x47,
  ArrowUp: 0x48,
  PageUp: 0x49,
  ArrowLeft: 0x4b,
  ArrowRight: 0x4d,
  End: 0x4f,
  ArrowDown: 0x50,
  PageDown: 0x51,
  Insert: 0x52,
  Delete: 0x53,
  MetaLeft: 0x5b,
  MetaRight: 0x5c,
  ContextMenu: 0x5d,
};

/** The scan code of the key `code` names; null for one the host can't be sent. */
export function scanCodeOf(code: string): ScanKey | null {
  const plain = PLAIN[code];
  if (plain !== undefined) return { scan: plain, extended: false };
  const extended = EXTENDED[code];
  if (extended !== undefined) return { scan: extended, extended: true };
  return null;
}

/** Where the remote picture shows in the window, in CSS pixels. */
export interface PictureRect {
  left: number;
  top: number;
  width: number;
  height: number;
}

/** Where a `width` x `height` picture shows when fitted into `box` ("Fit to window"):
 * centred, as large as its shape allows. */
export function fitRect(
  box: PictureRect,
  width: number,
  height: number,
): PictureRect {
  if (width <= 0 || height <= 0) return box;
  const scale = Math.min(box.width / width, box.height / height);
  // To a thousandth of a pixel: the scale's float noise is no part of the answer.
  const round = (value: number) => Math.round(value * 1000) / 1000;
  const shown = { width: round(width * scale), height: round(height * scale) };
  return {
    left: round(box.left + (box.width - shown.width) / 2),
    top: round(box.top + (box.height - shown.height) / 2),
    ...shown,
  };
}

/** A pointer at `point` (CSS pixels) as 0 to 65535 across the remote screen; off the
 * picture it is held to the edge. */
export function toRemote(
  point: { x: number; y: number },
  picture: PictureRect,
): { x: number; y: number } {
  const along = (at: number, from: number, size: number) =>
    Math.round(
      Math.min(1, Math.max(0, size > 0 ? (at - from) / size : 0)) * 65535,
    );
  return {
    x: along(point.x, picture.left, picture.width),
    y: along(point.y, picture.top, picture.height),
  };
}

/** A wheel event as Windows' wheel: 120 a notch, positive away from you (or right). */
export function wheelDelta(e: {
  deltaX: number;
  deltaY: number;
  deltaMode: number;
}): { delta: number; horizontal: boolean } | null {
  // Notches: Chromium scrolls 100 pixels or 3 lines a notch; a page is one.
  const notches = (d: number) =>
    e.deltaMode === 0 ? d / 100 : e.deltaMode === 1 ? d / 3 : d;
  if (e.deltaY !== 0) {
    return { delta: -Math.round(notches(e.deltaY) * 120), horizontal: false };
  }
  if (e.deltaX !== 0) {
    return { delta: Math.round(notches(e.deltaX) * 120), horizontal: true };
  }
  return null;
}

export type RemoteButton = "left" | "middle" | "right" | "back" | "forward";

/** A pointer event's button (0 left, 1 middle, 2 right, 3 back, 4 forward). */
export function mouseButton(button: number): RemoteButton | null {
  const buttons: readonly RemoteButton[] = [
    "left",
    "middle",
    "right",
    "back",
    "forward",
  ];
  return buttons[button] ?? null;
}
