import { expect, test } from "bun:test";
import { recoveryQuestion } from "./recovery";

test("the start-up question names the kept copies and where they are", () => {
  const folder = String.raw`C:\Users\me\.files\recovery\2026-12-31 18-02-11`;
  const question = recoveryQuestion([
    { copy: `${folder}\\notes.md`, original: String.raw`C:\work\notes.md` },
    { copy: `${folder}\\New text.txt`, original: null },
  ]);
  expect(question.message).toBe(
    "Windows ended your last session while Files' editor held unsaved text.",
  );
  expect(question.detail).toBe(
    `Files kept a copy of notes.md and New text.txt in ${folder}. Open them to save what you need over your files.`,
  );
  expect(question.confirm).toBe("Open the copies");
  expect(question.cancel).toBe("Not now");
  // One copy reads as one.
  expect(
    recoveryQuestion([{ copy: `${folder}\\a.txt`, original: null }]).detail,
  ).toBe(
    `Files kept a copy of a.txt in ${folder}. Open it to save what you need over your file.`,
  );
});
