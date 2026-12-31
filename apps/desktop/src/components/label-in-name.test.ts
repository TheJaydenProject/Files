import { expect, test } from "bun:test";
import { nameWithShown } from "./label-in-name";

test("a button's name holds the words it shows (WCAG 2.5.3)", () => {
  // The fix pass's axe scan: the viewer's "1:1" was named "Actual pixels" alone, and the
  // book reader's "1" and "2" "One column" and "Two columns", so speech control can't
  // say what's on the button.
  // The words shown come first, as WCAG advises (and axe 4.14 reads a bracketed form as
  // not holding them).
  expect(nameWithShown("Actual pixels", "1:1")).toBe("1:1, Actual pixels");
  expect(nameWithShown("One column", "1")).toBe("1, One column");
  // Words already in the name stay as they are.
  expect(nameWithShown("Fit", "Fit")).toBe("Fit");
  expect(nameWithShown("Speed 2x", "2x")).toBe("Speed 2x");
});
