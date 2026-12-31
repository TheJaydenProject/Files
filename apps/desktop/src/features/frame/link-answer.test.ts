import { beforeEach, expect, test } from "bun:test";
import type { LinkAnswer_Serialize as LinkAnswer } from "../../bindings";
import {
  registerCommand,
  resetRegistryForTests,
} from "../../commands/registry";
import { setFrameControls, WAITING_MAX } from "./active-frame";
import {
  type LinkHandlers,
  openTabAt,
  TOO_MANY_WAITING,
  takeLinkAnswer,
} from "./link-answer";

function recorder() {
  const seen: string[] = [];
  const to: LinkHandlers = {
    runCommand: (id, args) => seen.push(`run ${id} ${JSON.stringify(args)}`),
    openTab: (folder, name) => seen.push(`tab ${folder} ${name}`),
    connectLink: (id) => seen.push(`connect ${id}`),
    notify: (message) => seen.push(`say ${message}`),
  };
  return { seen, to };
}

beforeEach(() => {
  // A window whose frame has mounted, unless a test says otherwise.
  setFrameControls({} as never);
  resetRegistryForTests();
  registerCommand({
    id: "frame.view.tiles",
    on: "tab",
    areas: ["main"],
    title: "Tiles",
    run: () => {},
  });
  registerCommand({
    id: "ops.paste",
    on: "tab",
    areas: ["main"],
    title: "Paste",
    enabled: () => false,
    why: () => "The clipboard holds no files.",
    run: () => {},
  });
});

test("--run's command runs with its JSON arguments", () => {
  const { seen, to } = recorder();
  takeLinkAnswer(
    { kind: "command", id: "frame.view.tiles", args: '{"n":1}' },
    to,
  );
  takeLinkAnswer({ kind: "command", id: "frame.view.tiles", args: null }, to);
  expect(seen).toEqual([
    'run frame.view.tiles {"n":1}',
    "run frame.view.tiles undefined",
  ]);
});

test("a command that can't run now says why instead of running", () => {
  const { seen, to } = recorder();
  takeLinkAnswer({ kind: "command", id: "ops.paste", args: null }, to);
  takeLinkAnswer({ kind: "command", id: "no.such", args: null }, to);
  takeLinkAnswer({ kind: "command", id: "frame.view.tiles", args: "{" }, to);
  expect(seen).toEqual([
    "say Paste can't run now: The clipboard holds no files.",
    "say Files has no command “no.such”.",
    "say The arguments for frame.view.tiles aren't JSON.",
  ]);
});

test("--open-tab and --select open a tab, the cursor on the item named", () => {
  const { seen, to } = recorder();
  const links: LinkAnswer[] = [
    { kind: "openTab", folder: "C:\\x", name: null },
    { kind: "openTab", folder: "C:\\x", name: "a.txt" },
    { kind: "connectLink", id: "abc" },
    { kind: "notice", message: "hi" },
  ];
  for (const link of links) takeLinkAnswer(link, to);
  expect(seen).toEqual([
    "tab C:\\x null",
    "tab C:\\x a.txt",
    "connect abc",
    "say hi",
  ]);
});

test("commands a launch started Files with run once the frame mounts, in order", () => {
  // 13A fix X13 (review A-I5): on a cold start the window takes --run's commands before
  // its frame mounts; they wait for it, and are judged then, not before.
  const { seen, to } = recorder();
  setFrameControls(null);
  takeLinkAnswer({ kind: "command", id: "frame.view.tiles", args: null }, to);
  takeLinkAnswer({ kind: "command", id: "ops.paste", args: null }, to);
  takeLinkAnswer({ kind: "command", id: "frame.view.tiles", args: "[2]" }, to);
  expect(seen).toEqual([]);
  setFrameControls({} as never);
  expect(seen).toEqual([
    "run frame.view.tiles undefined",
    "say Paste can't run now: The clipboard holds no files.",
    "run frame.view.tiles [2]",
  ]);
});

test("only so many wait for the frame; one more is said, not kept (13A Y8)", () => {
  // A script launching `files --run` faster than the window starts.
  const { seen, to } = recorder();
  setFrameControls(null);
  for (let i = 0; i <= WAITING_MAX; i += 1) {
    takeLinkAnswer({ kind: "command", id: "frame.view.tiles", args: null }, to);
  }
  expect(seen).toEqual([`say ${TOO_MANY_WAITING}`]);
  setFrameControls({} as never);
  expect(seen.filter((line) => line.startsWith("run ")).length).toBe(
    WAITING_MAX,
  );
});

test("a tab asked for before the frame mounts opens once it does", () => {
  const opened: string[] = [];
  setFrameControls(null);
  openTabAt("C:\\early", "a.txt");
  expect(opened).toEqual([]);
  const frame = {
    openTabAt: (folder: string, name: string | null) =>
      opened.push(`${folder} ${name}`),
  };
  setFrameControls(frame as never);
  expect(opened).toEqual(["C:\\early a.txt"]);
  openTabAt("C:\\later", null);
  expect(opened).toEqual(["C:\\early a.txt", "C:\\later null"]);
  setFrameControls(null);
});
