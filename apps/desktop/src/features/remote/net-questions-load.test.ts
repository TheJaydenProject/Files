import { beforeEach, expect, test } from "bun:test";
import {
  type NetAsk,
  resetQuestionsForTests,
  startQuestions,
  waitingIdsForTests,
} from "./net-questions";

beforeEach(() => resetQuestionsForTests());

function ask(id: number): NetAsk {
  return { id, question: { kind: "uploadClash", name: `${id}.txt` } };
}

test("a loading window hears questions before it fetches what waits", async () => {
  // Review G30: fetched first, a question told before the listeners were in place was
  // missed.
  const steps: string[] = [];
  let tell: ((heard: NetAsk) => void) | null = null;
  await startQuestions({
    listenAsked: async (heard) => {
      await Promise.resolve();
      tell = heard;
      steps.push("asked");
    },
    listenEnded: async () => {
      await Promise.resolve();
      steps.push("ended");
    },
    pending: async () => {
      steps.push("fetch");
      // Told while the list is read: heard, and listed too, it waits once.
      tell?.(ask(2));
      return [ask(1), ask(2)];
    },
  });
  expect(steps.slice(0, 2).sort()).toEqual(["asked", "ended"]);
  expect(steps[2]).toBe("fetch");
  expect(waitingIdsForTests()).toEqual([2, 1]);
});

test("a question that ends while the window loads isn't shown", async () => {
  let end: ((id: number) => void) | null = null;
  await startQuestions({
    listenAsked: async () => {},
    listenEnded: async (heard) => {
      end = heard;
    },
    pending: async () => {
      // Answered in another window after the list was read, before it arrived.
      end?.(3);
      return [ask(3), ask(4)];
    },
  });
  expect(waitingIdsForTests()).toEqual([4]);
});

test("a pending list that can't be read shows nothing and breaks nothing", async () => {
  await startQuestions({
    listenAsked: async () => {},
    listenEnded: async () => {},
    pending: async () => null,
  });
  expect(waitingIdsForTests()).toEqual([]);
});
