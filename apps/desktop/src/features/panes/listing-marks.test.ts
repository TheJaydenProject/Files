import { expect, test } from "bun:test";
import { markListing, markListingOpen } from "./listing-marks";

const sorted = () => performance.getEntriesByName("listing:sorted").length;

test("only the tab that opened the latest listing marks it, and once", () => {
  markListingOpen(1);
  // The other pane re-renders while tab 1 still reads: it marks nothing.
  markListing(2, "listing:sorted");
  expect(sorted()).toBe(0);
  markListing(1, "listing:sorted");
  markListing(1, "listing:sorted");
  expect(sorted()).toBe(1);
  // A new listing starts over, in whichever tab opened it.
  markListingOpen(2);
  expect(sorted()).toBe(0);
  expect(performance.getEntriesByName("listing:open")).toHaveLength(1);
});
