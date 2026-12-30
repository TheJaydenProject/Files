import { expect, test } from "bun:test";
import {
  askDisconnect,
  driveLetterOf,
  isUncAddress,
  serverOf,
  shareLine,
} from "./smb-model";

test("smb.map names the share and its server", () => {
  expect(shareLine("\\\\nas\\media")).toBe("media is on nas.");
  expect(shareLine("\\\\nas\\media\\films")).toBe("media is on nas.");
  expect(shareLine("C:\\Users")).toBe("");
});

test("smb.ask says unsaved changes are lost only when files are open", () => {
  expect(askDisconnect("M:", true)).toBe(
    "Disconnect M: anyway? Unsaved changes in its open files are lost.",
  );
  expect(askDisconnect("M:", false)).toBe("Disconnect M: anyway?");
});

test("a pane's drive letter, share and server are read from its address", () => {
  expect(driveLetterOf("M:\\films")).toBe("M:");
  expect(driveLetterOf("m:\\")).toBe("M:");
  expect(driveLetterOf("\\\\nas\\media")).toBe(null);
  expect(isUncAddress("\\\\nas\\media\\x")).toBe(true);
  expect(isUncAddress("C:\\x")).toBe(false);
  expect(serverOf("\\\\nas\\media\\x")).toBe("nas");
  expect(serverOf("\\\\nas")).toBe("nas");
  expect(serverOf("C:\\x")).toBe(null);
});
