import { expect, test } from "bun:test";
import { linksWords, missingTargetWords } from "./links-model";

test("one link is named; many are counted, with the rest past the list", () => {
  expect(
    linksWords({ kind: "links", links: ["tree\\linked"], more: 0 }),
  ).toEqual({
    title: "“tree\\linked” is a link",
    intro:
      "Copy what it points at in its place, make the same link there, or skip it.",
    more: null,
  });
  const many = linksWords({ kind: "links", links: ["a", "b"], more: 3 });
  expect(many.title).toBe("5 links are in what's copied");
  expect(many.more).toBe("…and 3 more");
});

test("a missing target says so, and when its path is too long for Windows", () => {
  expect(
    missingTargetWords({
      kind: "missingTarget",
      folder: "D:\\new",
      long: false,
    }),
  ).toEqual({
    title: "“D:\\new” isn't there",
    message: "Create it, then copy into it?",
  });
  expect(
    missingTargetWords({ kind: "missingTarget", folder: "D:\\x", long: true })
      .message,
  ).toBe(
    "Its path is longer than the 260 characters Windows takes, so some programs can't open what's put in it. Create it anyway, or shorten the path.",
  );
});
