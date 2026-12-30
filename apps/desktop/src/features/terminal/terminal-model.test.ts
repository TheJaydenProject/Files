import { expect, test } from "bun:test";
import {
  decodeOutput,
  exitNote,
  follow,
  followStart,
  inputGate,
  openPlan,
  panelHeight,
  paneTarget,
  sizeAfterWheel,
  TERMINAL_SIZE,
  terminalSize,
  terminalTarget,
  webLink,
} from "./terminal-model";

test("Ctrl+wheel changes the text a pixel a notch, within its range", () => {
  expect(TERMINAL_SIZE.normal).toBe(14);
  expect(sizeAfterWheel(14, -100)).toBe(15);
  expect(sizeAfterWheel(14, 100)).toBe(13);
  expect(sizeAfterWheel(14, 0)).toBe(14);
  expect(sizeAfterWheel(TERMINAL_SIZE.max, -1)).toBe(TERMINAL_SIZE.max);
  expect(sizeAfterWheel(TERMINAL_SIZE.min, 1)).toBe(TERMINAL_SIZE.min);
});

test("what the shell printed arrives as base64 bytes", () => {
  expect([...decodeOutput("aGk=")]).toEqual([104, 105]);
  expect([...decodeOutput("")]).toEqual([]);
});

test("a shell that ended says so, with its code when it failed", () => {
  expect(exitNote(0)).toBe("The shell ended.");
  expect(exitNote(null)).toBe("The shell ended.");
  expect(exitNote(1)).toBe("The shell ended (exit code 1).");
});

test("what the terminal sends before the shell has its id waits, then goes in order", async () => {
  const sent: string[] = [];
  const done: (() => void)[] = [];
  const gate = inputGate(
    (id, data) =>
      new Promise<void>((resolve) => {
        sent.push(`${id}:${data}`);
        done.push(resolve);
      }),
  );
  // The console asks where the cursor is before terminal_open returns: the answer waits.
  gate.type("\x1b[1;1R");
  gate.type("a");
  expect(sent).toEqual([]);
  gate.open(7);
  expect(sent).toEqual(["7:\x1b[1;1Ra"]);
  // While a write is on its way, what is typed waits and then goes in one, in order.
  gate.type("b");
  gate.type("c");
  expect(sent).toEqual(["7:\x1b[1;1Ra"]);
  done.shift()?.();
  await Bun.sleep(0);
  expect(sent).toEqual(["7:\x1b[1;1Ra", "7:bc"]);
  done.shift()?.();
  await Bun.sleep(0);
  gate.type("d");
  expect(sent).toEqual(["7:\x1b[1;1Ra", "7:bc", "7:d"]);
});

test("the text size is clamped where it's used", () => {
  expect(terminalSize(14)).toBe(14);
  expect(terminalSize(0)).toBe(TERMINAL_SIZE.min);
  expect(terminalSize(400)).toBe(TERMINAL_SIZE.max);
  expect(terminalSize(Number.NaN)).toBe(TERMINAL_SIZE.normal);
});

test("Open terminal here moves a shell that can follow, asks before ending one that can't", () => {
  expect(openPlan(false, false)).toBe("start");
  expect(openPlan(true, true)).toBe("goTo");
  expect(openPlan(true, false)).toBe("ask");
});

test("only web links open from the terminal", () => {
  expect(webLink("https://example.com/a?b=1")).toBe(
    "https://example.com/a?b=1",
  );
  expect(webLink("http://localhost:3000/")).toBe("http://localhost:3000/");
  for (const uri of [
    "file:///C:/Windows",
    "javascript:alert(1)",
    "ms-settings:",
    "C:\\x",
    "",
  ]) {
    expect(webLink(uri)).toBeNull();
  }
});

test("follow: a pane that moves on during a go-to isn't dragged back (A, B, C)", () => {
  const options = (paneAddress: string) => ({
    followsPane: true,
    paneFollows: true,
    canGoTo: true,
    paneAddress,
  });
  let state = followStart(String.raw`C:\A`);
  // The shell's first prompt in A moves nothing.
  let step = follow(
    state,
    { kind: "where", path: String.raw`C:\A`, fs: true },
    options(String.raw`C:\A`),
  );
  expect(step.action).toBeNull();
  // The pane goes to B: the shell is sent there.
  step = follow(
    step.state,
    { kind: "pane", address: String.raw`C:\B` },
    options(String.raw`C:\B`),
  );
  expect(step.action).toEqual({ kind: "goTo", folder: String.raw`C:\B` });
  // Before the shell answers, the pane goes on to C: nothing yet, one go-to at a time.
  step = follow(
    step.state,
    { kind: "pane", address: String.raw`C:\C` },
    options(String.raw`C:\C`),
  );
  expect(step.action).toBeNull();
  // The answer for B: the where after it is Files' own and never moves the pane.
  step = follow(
    step.state,
    { kind: "went", path: String.raw`C:\B` },
    options(String.raw`C:\C`),
  );
  step = follow(
    step.state,
    { kind: "where", path: String.raw`C:\B`, fs: true },
    options(String.raw`C:\C`),
  );
  expect(step.action).toBeNull();
  // The next look at the pane sends the shell on to C.
  step = follow(
    step.state,
    { kind: "pane", address: String.raw`C:\C` },
    options(String.raw`C:\C`),
  );
  expect(step.action).toEqual({ kind: "goTo", folder: String.raw`C:\C` });
  state = step.state;
  step = follow(
    state,
    { kind: "went", path: String.raw`C:\C` },
    options(String.raw`C:\C`),
  );
  step = follow(
    step.state,
    { kind: "where", path: String.raw`C:\C`, fs: true },
    options(String.raw`C:\C`),
  );
  // A cd in the shell moves the pane, and the pane arriving there sends nothing back.
  step = follow(
    step.state,
    { kind: "where", path: String.raw`C:\D`, fs: true },
    options(String.raw`C:\C`),
  );
  expect(step.action).toEqual({ kind: "openPane", folder: String.raw`C:\D` });
  step = follow(
    step.state,
    { kind: "pane", address: String.raw`C:\D` },
    options(String.raw`C:\D`),
  );
  expect(step.action).toBeNull();
});

test("follow: switches off, a refused go-to and an ended shell send nothing", () => {
  const off = {
    followsPane: false,
    paneFollows: false,
    canGoTo: true,
    paneAddress: "",
  };
  let step = follow(
    followStart(String.raw`C:\A`),
    { kind: "where", path: String.raw`C:\A`, fs: true },
    off,
  );
  step = follow(
    step.state,
    { kind: "pane", address: String.raw`C:\B` },
    { ...off, paneAddress: String.raw`C:\B` },
  );
  expect(step.action).toBeNull();
  step = follow(
    step.state,
    { kind: "where", path: String.raw`C:\E`, fs: true },
    off,
  );
  expect(step.action).toBeNull();
  // A shell that can't take the chord now is asked again once it can.
  const on = {
    followsPane: true,
    paneFollows: true,
    canGoTo: false,
    paneAddress: String.raw`C:\F`,
  };
  step = follow(step.state, { kind: "pane", address: String.raw`C:\F` }, on);
  expect(step.action).toBeNull();
  step = follow(
    step.state,
    { kind: "pane", address: String.raw`C:\F` },
    { ...on, canGoTo: true },
  );
  expect(step.action).toEqual({ kind: "goTo", folder: String.raw`C:\F` });
  // A go-to that failed lets the next one go.
  step = follow(step.state, { kind: "goErr" }, on);
  expect(step.state.goingTo).toBeNull();
  // The shell ended: nothing of it is kept.
  step = follow(step.state, { kind: "exit" }, on);
  expect(step.state).toEqual({
    ...followStart(step.state.lastPaneAddress),
    lastPaneAddress: step.state.lastPaneAddress,
  });
});

test("the terminal follows the pane to folders on this PC it isn't in already", () => {
  expect(terminalTarget(String.raw`C:\work\sub`, String.raw`C:\work`)).toBe(
    String.raw`C:\work\sub`,
  );
  // The same folder, however its case or last backslash is written: nothing to do.
  expect(terminalTarget("c:\\WORK\\", String.raw`C:\work`)).toBeNull();
  expect(terminalTarget("D:\\", "D:\\")).toBeNull();
  // Places a shell can't stand in.
  expect(terminalTarget(String.raw`zip://C:\a.zip|in`, "C:\\")).toBeNull();
  expect(terminalTarget("pc://This PC", "C:\\")).toBeNull();
  expect(terminalTarget("ssh://host/home", "C:\\")).toBeNull();
  // A share is a folder too; with no folder known yet, any folder is new.
  expect(terminalTarget(String.raw`\\server\share`, null)).toBe(
    String.raw`\\server\share`,
  );
});

test("the pane follows the terminal to a folder it isn't showing", () => {
  expect(paneTarget(String.raw`C:\work\sub`, String.raw`C:\work`)).toBe(
    String.raw`C:\work\sub`,
  );
  expect(paneTarget(String.raw`C:\Work`, "c:\\work\\")).toBeNull();
});

test("the panel keeps room for the panes above it", () => {
  expect(panelHeight(300, 900)).toBe(300);
  expect(panelHeight(20, 900)).toBe(80);
  expect(panelHeight(850, 900)).toBe(740);
});
