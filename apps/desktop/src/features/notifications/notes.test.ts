import { beforeEach, expect, test } from "bun:test";
import {
  clearFinished,
  endNote,
  notesNow,
  notify,
  resetNotesForTests,
} from "./notes";

beforeEach(() => resetNotesForTests());

test("notes come newest first; clearing the finished ones keeps the live ones", () => {
  notify("Copy finished: 3 items done", false, 1);
  const waiting = notify("Waiting for Windows…", true, 2);
  expect(notesNow().map((n) => n.text)).toEqual([
    "Waiting for Windows…",
    "Copy finished: 3 items done",
  ]);
  clearFinished();
  expect(notesNow().map((n) => n.id)).toEqual([waiting]);
  endNote(waiting, "Admin mode is on.");
  expect(notesNow()[0]).toMatchObject({
    text: "Admin mode is on.",
    isLive: false,
  });
  clearFinished();
  expect(notesNow()).toEqual([]);
});
