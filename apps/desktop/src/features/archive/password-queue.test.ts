import { beforeEach, expect, test } from "bun:test";
import {
  answerPassword,
  askPassword,
  currentAsk,
  giveUpPasswords,
  resetPasswordsForTests,
} from "./password-queue";

beforeEach(resetPasswordsForTests);

test("each archive waits its turn; one answer serves one", async () => {
  const first = askPassword(String.raw`C:\a.zip`);
  const second = askPassword(String.raw`C:\b.7z`);
  expect(currentAsk()).toEqual({ file: String.raw`C:\a.zip`, wasWrong: false });
  answerPassword("one", false);
  expect(await first).toBe("one");
  expect(currentAsk()?.file).toBe(String.raw`C:\b.7z`);
  answerPassword("two", false);
  expect(await second).toBe("two");
  expect(currentAsk()).toBeNull();
});

test("asking again for an archive already waiting joins that ask", async () => {
  const listing = askPassword(String.raw`C:\a.7z`);
  const opening = askPassword(String.raw`c:\A.7Z`, true);
  // One ask, now saying the last password was wrong.
  expect(currentAsk()).toEqual({ file: String.raw`C:\a.7z`, wasWrong: true });
  answerPassword("pw", false);
  expect(await Promise.all([listing, opening])).toEqual(["pw", "pw"]);
  expect(currentAsk()).toBeNull();
});

test("Use for the others answers every archive waiting", async () => {
  const asks = [
    askPassword(String.raw`C:\a.zip`),
    askPassword(String.raw`C:\b.zip`),
    askPassword(String.raw`C:\c.zip`),
  ];
  answerPassword("same", true);
  expect(await Promise.all(asks)).toEqual(["same", "same", "same"]);
  expect(currentAsk()).toBeNull();
});

test("a wrong password asks again saying so; giving up answers every waiting one", async () => {
  const again = askPassword(String.raw`C:\a.zip`, true);
  const other = askPassword(String.raw`C:\b.zip`);
  expect(currentAsk()).toEqual({ file: String.raw`C:\a.zip`, wasWrong: true });
  giveUpPasswords();
  // Every job waiting is told it was tried, and none is asked again.
  expect(await Promise.all([again, other])).toEqual([null, null]);
  expect(currentAsk()).toBeNull();
});
