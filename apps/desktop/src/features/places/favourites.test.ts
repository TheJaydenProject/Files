import { expect, test } from "bun:test";
import { favouritePlace } from "./favourites";

test("a search's results are no place to keep: their ids start again each session", () => {
  expect(favouritePlace(String.raw`C:\Users\u`)).toBe(String.raw`C:\Users\u`);
  expect(favouritePlace("pc://This PC")).toBe("pc://This PC");
  expect(favouritePlace(String.raw`zip://C:\a.zip|docs`)).toBe(
    String.raw`zip://C:\a.zip|docs`,
  );
  expect(favouritePlace("search://3")).toBeNull();
});
