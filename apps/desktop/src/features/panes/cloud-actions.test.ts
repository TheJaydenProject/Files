import { expect, test } from "bun:test";
import { cloudOutcomeMessage } from "./cloud-actions";

test("what OneDrive was asked, and each refusal with its reason, are said", () => {
  expect(cloudOutcomeMessage({ done: 1, refused: [] }, false)).toBe(
    "OneDrive frees the space of 1 file.",
  );
  expect(cloudOutcomeMessage({ done: 3, refused: [] }, true)).toBe(
    "OneDrive keeps 3 files on this device.",
  );
  expect(
    cloudOutcomeMessage(
      { done: 0, refused: ["draft.docx: It hasn't finished uploading."] },
      false,
    ),
  ).toBe("draft.docx: It hasn't finished uploading.");
  expect(
    cloudOutcomeMessage(
      { done: 2, refused: ["a.docx: It's open in another program."] },
      false,
    ),
  ).toBe(
    "OneDrive frees the space of 2 files. a.docx: It's open in another program.",
  );
});
