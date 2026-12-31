import { afterAll, beforeAll, expect, test } from "bun:test";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import type { MaxButtonLook } from "../../bindings";
import { listenToWindowState } from "./window-state";

/** Who listens: any window ("Any"), or one window by its label. */
interface Target {
  kind: string;
  label?: string;
}

const listeners: { event: string; target: Target; handler: number }[] = [];
const hadWindow = "window" in globalThis;

beforeAll(() => {
  // Bun has no window; Tauri's API and its mocks keep their state on one.
  if (!hadWindow) (globalThis as { window?: unknown }).window = globalThis;
  mockWindows("main", "files-2");
  mockIPC((cmd, payload) => {
    const args = payload as { event: string; target: Target; handler: number };
    if (cmd === "plugin:event|listen") {
      listeners.push({
        event: args.event,
        target: args.target,
        handler: args.handler,
      });
      return args.handler;
    }
    return null;
  });
});

afterAll(() => {
  clearMocks();
  if (!hadWindow) delete (globalThis as { window?: unknown }).window;
});

/**
 * Sends `event` as Rust's emit_to(window, label) does, by Tauri's own rule (tauri 2.13,
 * event/listener.rs and manager/mod.rs): the window labelled `label` hears it, and so
 * does every listener for any target.
 */
function sendTo(label: string, event: string, payload: unknown): void {
  const tauri = (
    window as unknown as {
      __TAURI_INTERNALS__: { runCallback(id: number, data: unknown): void };
    }
  ).__TAURI_INTERNALS__;
  for (const l of listeners) {
    const hears = l.target.kind === "Any" || l.target.label === label;
    if (l.event === event && hears) {
      tauri.runCallback(l.handler, { event, id: l.handler, payload });
    }
  }
}

test("a window's titlebar takes its own window's state, never another's", async () => {
  const looks: MaxButtonLook[] = [];
  const maximized: boolean[] = [];
  const stop = listenToWindowState({
    look: (look) => looks.push(look),
    maximized: (isMaximized) => maximized.push(isMaximized),
  });
  await Bun.sleep(0);
  // files-2 is maximized and its button hovered: main's titlebar stays as it was.
  sendTo("files-2", "window-state-changed", { maximized: true });
  sendTo("files-2", "window-button-state", { look: "hovered" });
  expect(maximized).toEqual([]);
  expect(looks).toEqual([]);
  // main's own state reaches it.
  sendTo("main", "window-state-changed", { maximized: true });
  sendTo("main", "window-button-state", { look: "pressed" });
  expect(maximized).toEqual([true]);
  expect(looks).toEqual(["pressed"]);
  stop();
});
