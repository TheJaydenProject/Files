import { afterAll, beforeAll, expect, test } from "bun:test";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { markUnsavedAgain } from "./active-editor";
import { setStore, type Tab } from "./editor-store";

const invoked: { cmd: string; args: unknown }[] = [];
const hadWindow = "window" in globalThis;

beforeAll(() => {
  // Bun has no window; Tauri's API and its mocks keep their state on one.
  if (!hadWindow) (globalThis as { window?: unknown }).window = globalThis;
  mockWindows("editor");
  mockIPC((cmd, args) => {
    invoked.push({ cmd, args });
    return null;
  });
});

afterAll(() => {
  clearMocks();
  if (!hadWindow) delete (globalThis as { window?: unknown }).window;
});

test("Files staying after an exit question tells Rust again what the tabs hold", async () => {
  // Review H5: "Close without saving" let go of the changes before the close the
  // question then held; Rust hears again that a tab is changed, or that none is.
  setStore({ tabs: [{ isChanged: true } as Tab] });
  markUnsavedAgain();
  await Bun.sleep(0);
  expect(invoked).toContainEqual({
    cmd: "editor_mark_unsaved",
    args: { request: { unsaved: true } },
  });
  invoked.length = 0;
  setStore({ tabs: [{ isChanged: false } as Tab] });
  markUnsavedAgain();
  await Bun.sleep(0);
  expect(invoked).toContainEqual({
    cmd: "editor_mark_unsaved",
    args: { request: { unsaved: false } },
  });
});
