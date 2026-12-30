import { beforeEach, expect, test } from "bun:test";
import {
  currentQuestion,
  dropQuestion,
  pushQuestion,
  questionWords,
  resetQuestionsForTests,
} from "./net-questions";

beforeEach(() => resetQuestionsForTests());

test("a new host key shows its fingerprint and asks for a deliberate yes", () => {
  const words = questionWords({
    kind: "hostKey",
    host: "box.lan",
    port: 2222,
    keyType: "ssh-ed25519",
    fingerprint: "SHA256:abc",
  });
  expect(words.title).toBe("box.lan:2222 is a server Files hasn't met before");
  expect(words.detail).toBe(
    "Its ssh-ed25519 key's fingerprint is SHA256:abc. Accept it only if it matches the server's own.",
  );
  expect(words.asksText).toBe(false);
  expect(
    questionWords({
      kind: "hostKey",
      host: "box.lan",
      port: 22,
      keyType: "ssh-rsa",
      fingerprint: "SHA256:x",
    }).title,
  ).toBe("box.lan is a server Files hasn't met before");
});

test("passwords and passphrases say when the last one was refused", () => {
  const first = questionWords({
    kind: "password",
    user: "me",
    host: "box.lan",
    wrong: false,
  });
  expect(first.title).toBe("Password for me on box.lan");
  expect(first.detail).toBe("");
  expect(first.asksText).toBe(true);
  expect(
    questionWords({
      kind: "password",
      user: "me",
      host: "box.lan",
      wrong: true,
    }).detail,
  ).toBe("Wrong password. Try again.");
  const key = questionWords({
    kind: "passphrase",
    keyFile: "C:\\Users\\me\\.ssh\\id_ed25519",
    wrong: true,
  });
  expect(key.title).toBe("Passphrase for id_ed25519");
  expect(key.detail).toBe("Wrong passphrase. Try again.");
});

test("a server's own prompts and an upload clash read plainly", () => {
  expect(
    questionWords({
      kind: "prompts",
      host: "box.lan",
      name: "",
      instructions: "Use your token.",
      prompts: [{ text: "Code: ", echo: false }],
    }),
  ).toEqual({
    title: "box.lan asks",
    detail: "Use your token.",
    asksText: true,
  });
  expect(questionWords({ kind: "uploadClash", name: "a.conf" }).title).toBe(
    "a.conf changed on the server while you edited it",
  );
});

test("questions wait in turn; dropping one shows the next", () => {
  expect(currentQuestion()).toBe(null);
  pushQuestion({ id: 1, question: { kind: "uploadClash", name: "a" } });
  pushQuestion({ id: 2, question: { kind: "uploadClash", name: "b" } });
  expect(currentQuestion()?.id).toBe(1);
  dropQuestion(1);
  expect(currentQuestion()?.id).toBe(2);
  dropQuestion(2);
  expect(currentQuestion()).toBe(null);
});
