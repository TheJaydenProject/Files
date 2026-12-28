import { expect, test } from "bun:test";
import { describeTakeover } from "./takeover-lines";

const NOTHING = {
  folders: false,
  winE: false,
  trayHoldsWinE: false,
  winEHeld: false,
};

test("nothing taken over says nothing", () => {
  expect(describeTakeover(NOTHING)).toEqual([]);
});

test("folders and Win+E together get one line", () => {
  expect(describeTakeover({ ...NOTHING, folders: true, winE: true })).toEqual([
    "Folders and Win+E open in Files now.",
  ]);
  expect(describeTakeover({ ...NOTHING, folders: true })).toEqual([
    "Folders open in Files now.",
  ]);
  expect(describeTakeover({ ...NOTHING, winE: true })).toEqual([
    "Win+E opens Files now.",
  ]);
});

test("the tray's hold on Win+E waits for File Explorer to restart", () => {
  const asked = { ...NOTHING, winE: true, trayHoldsWinE: true };
  expect(describeTakeover(asked)).toContain(
    "Restart File Explorer to let the tray hold Win+E.",
  );
  expect(describeTakeover({ ...asked, winEHeld: true })).toContain(
    "Win+E held by the tray",
  );
  expect(describeTakeover({ ...NOTHING, winEHeld: true })).toEqual([
    "The tray holds Win+E until File Explorer restarts.",
  ]);
});
