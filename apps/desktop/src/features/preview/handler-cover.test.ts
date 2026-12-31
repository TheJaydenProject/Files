import { expect, test } from "bun:test";
import { hasRoom, isCovered } from "./handler-cover";

const area = { left: 500, top: 100, right: 800, bottom: 700 };

test("the handler steps aside for whatever of Files' is over its panel (13A fix X6)", () => {
  // A menu, a dialog, a job card or a note reaching over the area.
  expect(
    isCovered(area, [{ left: 700, top: 650, right: 900, bottom: 760 }]),
  ).toBe(true);
  expect(
    isCovered(area, [{ left: 0, top: 0, right: 2000, bottom: 2000 }]),
  ).toBe(true);
  // Beside it, touching its edge, or laid out at no size (hidden): no.
  expect(isCovered(area, [{ left: 0, top: 0, right: 499, bottom: 900 }])).toBe(
    false,
  );
  expect(
    isCovered(area, [{ left: 800, top: 100, right: 900, bottom: 700 }]),
  ).toBe(false);
  expect(
    isCovered(area, [{ left: 600, top: 300, right: 600, bottom: 300 }]),
  ).toBe(false);
  expect(isCovered(area, [])).toBe(false);
});

test("an empty or hidden panel shows no handler (13A fix X7)", () => {
  expect(hasRoom({ width: 312, height: 715 })).toBe(true);
  expect(hasRoom({ width: 0, height: 715 })).toBe(false);
  expect(hasRoom({ width: 312, height: 0 })).toBe(false);
});
