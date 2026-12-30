import { expect, test } from "bun:test";
import {
  discardQuestion,
  editStateWords,
  remoteChild,
  rowLabel,
} from "./edit-model";

test("an edited copy's state reads as words, with the try count after a failure", () => {
  expect(editStateWords("clean", 0)).toBe("Uploaded");
  expect(editStateWords("edited", 0)).toBe("Changed here, not uploaded");
  expect(editStateWords("uploading", 0)).toBe("Uploading…");
  expect(editStateWords("failed", 2)).toBe("Upload failed (try 2)");
});

test("deleting a copy with changes not sent warns that they are lost", () => {
  expect(discardQuestion("clean")).toBe(null);
  expect(discardQuestion("edited")).toBe(
    "Its changes are lost. Delete it here anyway?",
  );
  expect(discardQuestion("failed")).toBe(
    "Its changes are lost. Delete it here anyway?",
  );
});

test("a remote row's name keeps its % and \\ through the address", () => {
  // Rust decodes %xx and reads \ as a separator, so the name goes in encoded.
  expect(remoteChild("ssh://h/srv", "Q3%20report.pdf")).toBe(
    "ssh://h/srv/Q3%2520report.pdf",
  );
  expect(remoteChild("https://h/", "a\\b.txt")).toBe("https://h/a%5Cb.txt");
  expect(remoteChild("https://h/x", "50% off")).toBe("https://h/x/50%25 off");
});

test("a repeated row button names its row for screen readers", () => {
  expect(rowLabel("Upload again", "/srv/a.conf")).toBe(
    "Upload again /srv/a.conf",
  );
  expect(rowLabel("Remove", "Home box")).toBe("Remove Home box");
});

test("a remote row's address is its folder's with its name", () => {
  expect(remoteChild("ssh://me@box.lan/srv", "a.conf")).toBe(
    "ssh://me@box.lan/srv/a.conf",
  );
  expect(remoteChild("https://h/", "My Notes.txt")).toBe(
    "https://h/My Notes.txt",
  );
});
