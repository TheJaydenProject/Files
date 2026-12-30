import { describe, expect, test } from "bun:test";
import { fractionDown, positionOf, resumeOf } from "./pdf-resume";

describe("resuming a PDF", () => {
  test("opens where it was left, kept inside this document", () => {
    expect(
      resumeOf({ page: 41, scroll: 0.35, columns: 2, zoom: "fit" }, 100),
    ).toEqual({ page: 41, scroll: 0.35, columns: 2, zoom: "fit" });
    // The file got shorter, or reading.toml was edited by hand.
    expect(
      resumeOf({ page: 41, scroll: 3, columns: 9, zoom: 1.5 }, 12),
    ).toEqual({ page: 12, scroll: 1, columns: 5, zoom: 1.5 });
    expect(
      resumeOf({ page: 0, scroll: null, columns: 0, zoom: null }, 12),
    ).toEqual({ page: 1, scroll: 0, columns: 1, zoom: "fit" });
    expect(
      resumeOf({ page: 3, scroll: 0, columns: 1, zoom: 400 }, 12)?.zoom,
    ).toBe(10);
    expect(resumeOf(null, 12)).toBeNull();
  });

  test("the position is the page at the top and how far down it the view is", () => {
    expect(fractionDown(1000, 800, 1200)).toBe(0.25);
    expect(fractionDown(1000, 800, 900)).toBe(0);
    expect(fractionDown(1000, 800, 2500)).toBe(1);
    expect(fractionDown(1000, 0, 1200)).toBe(0);
    expect(positionOf(7, 0.5, 3, "fit")).toEqual({
      page: 7,
      scroll: 0.5,
      columns: 3,
      zoom: "fit",
    });
  });
});
