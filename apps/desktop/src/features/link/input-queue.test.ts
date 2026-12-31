import { expect, test } from "bun:test";
import type { InputEventDto } from "../../bindings";
import { type InputItem, InputQueue, takeUps } from "./input-queue";

const key = (scan: number, down: boolean): InputEventDto => ({
  kind: "key",
  scan,
  extended: false,
  down,
});
const move = (x: number, y: number): InputEventDto => ({
  kind: "mouse",
  x,
  y,
  button: null,
  down: false,
});

/** A queue whose every call takes a few milliseconds, as a busy session does. */
function slowQueue(fails: (item: InputItem) => boolean = () => false) {
  const sent: InputItem[] = [];
  const queue = new InputQueue(async (item) => {
    sent.push(item);
    await new Promise((resolve) => setTimeout(resolve, 5));
    if (fails(item)) throw new Error("the session ended");
  });
  return { sent, queue };
}

test("a key let go always gets there, and moves waiting fold into the newest (K5)", async () => {
  const { sent, queue } = slowQueue();
  queue.push([key(30, true)]);
  for (let x = 0; x < 50; x++) queue.move(x, x);
  queue.push([key(30, false)]);
  await queue.idle();
  expect(sent).toEqual([
    { kind: "input", events: [key(30, true)] },
    { kind: "input", events: [move(49, 49)] },
    { kind: "input", events: [key(30, false)] },
  ]);
});

test("nothing jumps ahead: a move never passes a key, and a paste keeps its place", async () => {
  const { sent, queue } = slowQueue();
  const ctrlV = [key(0x1d, true), key(0x2f, true)];
  queue.push([key(30, true)]);
  queue.move(1, 1);
  queue.paste(ctrlV);
  queue.move(2, 2);
  queue.push([key(0x2f, false), key(0x1d, false)]);
  await queue.idle();
  expect(sent).toEqual([
    { kind: "input", events: [key(30, true)] },
    { kind: "input", events: [move(1, 1)] },
    { kind: "paste", events: ctrlV },
    { kind: "input", events: [move(2, 2)] },
    { kind: "input", events: [key(0x2f, false), key(0x1d, false)] },
  ]);
});

test("a call that fails doesn't stop the ones behind it", async () => {
  const { sent, queue } = slowQueue((item) => item.kind === "paste");
  queue.paste([key(0x2f, true)]);
  queue.push([key(0x2f, false)]);
  await queue.idle();
  expect(sent.map((item) => item.kind)).toEqual(["paste", "input"]);
});

test("losing the pointer lets go of the buttons; losing the keyboard lets go of all", () => {
  const held = new Map<string, InputEventDto>([
    ["KeyA", key(30, false)],
    ["button:left", { kind: "mouse", x: 5, y: 6, button: "left", down: false }],
  ]);
  expect(takeUps(held, true)).toEqual([
    { kind: "mouse", x: 5, y: 6, button: "left", down: false },
  ]);
  expect([...held.keys()]).toEqual(["KeyA"]);
  expect(takeUps(held, false)).toEqual([key(30, false)]);
  expect(held.size).toBe(0);
});
