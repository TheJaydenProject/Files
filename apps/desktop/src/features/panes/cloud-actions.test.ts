import { expect, test } from "bun:test";
import { cloudOutcomeMessage } from "./cloud-actions";

test("what the cloud provider was asked, and each refusal with its reason, are said", () => {
  // 13A fix X30: in words for any provider, not only OneDrive.
  expect(cloudOutcomeMessage({ done: 1, refused: [] }, false)).toBe(
    "Freeing up the space of 1 file.",
  );
  expect(cloudOutcomeMessage({ done: 3, refused: [] }, true)).toBe(
    "Keeping 3 files on this device.",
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
    "Freeing up the space of 2 files. a.docx: It's open in another program.",
  );
});
