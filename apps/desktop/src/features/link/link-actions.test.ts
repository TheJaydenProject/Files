import { beforeEach, expect, test } from "bun:test";
import { getCommand, resetRegistryForTests } from "../../commands/registry";
import { type Confirmation, focusesCancel, mayConfirm } from "../ops/confirm";
import { registerLinkActions, SERVE_ON_QUESTION } from "./link-actions";

const CTX = { area: "main" as const };

let asked: Confirmation[] = [];
let served: boolean[] = [];
let answer = false;
let ran: string[] = [];

beforeEach(() => {
  asked = [];
  served = [];
  answer = false;
  ran = [];
  resetRegistryForTests();
  registerLinkActions({
    ask: async (question) => {
      asked.push(question);
      return answer;
    },
    setServe: async (on) => {
      served.push(on);
    },
    disconnect: async () => {
      ran.push("disconnect");
    },
    openSettings: () => {
      ran.push("settings");
    },
  });
});

async function run(id: string): Promise<void> {
  const command = getCommand(id);
  expect(command).toBeDefined();
  await command?.run(CTX);
}

test("serve_on_link_still_asks: only Turn on turns server mode on", async () => {
  // DESIGN B-11: files-app://link-serve-on runs this command, never a silent switch.
  await run("link.serve-on");
  expect(asked).toEqual([SERVE_ON_QUESTION]);
  expect(served).toEqual([]);
  answer = true;
  await run("link.serve-on");
  expect(served).toEqual([true]);
  expect(SERVE_ON_QUESTION.confirm).toBe("Turn on");
});

test("the serve-on question starts on Cancel and takes no press too soon, held or twice", () => {
  // Any web page can raise it (K4): a stray Enter, or a click meant for the page, says no.
  expect(focusesCancel(SERVE_ON_QUESTION)).toBe(true);
  const press = { isRepeat: false, shownMs: 400, isAnswered: false };
  expect(mayConfirm(SERVE_ON_QUESTION, press)).toBe(true);
  expect(mayConfirm(SERVE_ON_QUESTION, { ...press, shownMs: 120 })).toBe(false);
  expect(mayConfirm(SERVE_ON_QUESTION, { ...press, isRepeat: true })).toBe(
    false,
  );
  expect(mayConfirm(SERVE_ON_QUESTION, { ...press, isAnswered: true })).toBe(
    false,
  );
});

test("stopping server mode or a session acts at once, and Link settings opens", async () => {
  await run("link.serve-off");
  await run("link.disconnect");
  await run("link.settings");
  expect(asked).toEqual([]);
  expect(served).toEqual([false]);
  expect(ran).toEqual(["disconnect", "settings"]);
  // Links and the tray reach these; the palette doesn't offer them.
  for (const id of [
    "link.serve-on",
    "link.serve-off",
    "link.disconnect",
    "link.settings",
  ]) {
    expect(getCommand(id)?.palette).toBe(false);
  }
});
