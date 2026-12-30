import { expect, test } from "bun:test";
import { COMBOS, comboEvents, REFUSED_COMBOS, REFUSED_REASON } from "./combos";

const down = (scan: number, extended = false) => ({
  kind: "key" as const,
  scan,
  extended,
  down: true,
});
const up = (scan: number, extended = false) => ({
  kind: "key" as const,
  scan,
  extended,
  down: false,
});
const combo = (label: string) => {
  const found = COMBOS.find((c) => c.label === label);
  if (found === undefined) throw new Error(`no ${label}`);
  return found;
};

test("combos_map_to_scancodes: presses in order, lets go in reverse", () => {
  expect(comboEvents(combo("Alt+Tab"))).toEqual([
    down(0x38),
    down(0x0f),
    up(0x0f),
    up(0x38),
  ]);
  expect(comboEvents(combo("Win+R"))).toEqual([
    down(0x5b, true),
    down(0x13),
    up(0x13),
    up(0x5b, true),
  ]);
  expect(comboEvents(combo("Ctrl+Shift+Esc"))).toEqual([
    down(0x1d),
    down(0x2a),
    down(0x01),
    up(0x01),
    up(0x2a),
    up(0x1d),
  ]);
});

test("the pill offers Part II's nine combos, in its order", () => {
  expect(COMBOS.map((c) => c.label)).toEqual([
    "Alt+Tab",
    "Windows key",
    "Win+R",
    "Win+D",
    "Win+Shift+S",
    "Ctrl+Esc",
    "Ctrl+Shift+Esc",
    "Alt+F4",
    "Print Screen",
  ]);
  // Print Screen is the extended 37, as Windows maps it to VK_SNAPSHOT.
  expect(comboEvents(combo("Print Screen"))).toEqual([
    down(0x37, true),
    up(0x37, true),
  ]);
});

test("win_l_is_not_offered: Win+L and Ctrl+Alt+Del are refused with the reason", () => {
  const offered = COMBOS.map((c) => c.label);
  expect(offered).not.toContain("Win+L");
  expect(offered).not.toContain("Ctrl+Alt+Del");
  // No combo sends either sequence by another name.
  const sends = (scans: number[]) =>
    COMBOS.some(
      (c) =>
        c.keys.length === scans.length &&
        c.keys.every((k, i) => k.scan === scans[i]),
    );
  expect(sends([0x5b, 0x26])).toBe(false);
  expect(sends([0x1d, 0x38, 0x53])).toBe(false);
  expect(REFUSED_COMBOS).toEqual(["Win+L", "Ctrl+Alt+Del"]);
  expect(REFUSED_REASON).toBe(
    "Windows only takes this from the real keyboard.",
  );
});
