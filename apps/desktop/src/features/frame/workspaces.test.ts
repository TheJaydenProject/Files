import { expect, test } from "bun:test";
import type {
  LayoutDto_Deserialize,
  LayoutDto_Serialize,
} from "../../bindings";
import {
  deleteWorkspaceNamed,
  openWorkspaceNamed,
  replacesWorkspace,
  saveWorkspaceAs,
  type WorkspaceDeps,
  workspaceNameProblem,
} from "./workspaces";

const shown: LayoutDto_Deserialize = {
  frame: { source: 1, split: 0.3, tree: false },
  panes: [
    { tab: [{ place: "C:\\src" }], active: 0 },
    { tab: [{ place: "D:\\notes" }], active: 0 },
  ],
};

function fake(over: Partial<WorkspaceDeps> = {}) {
  const seen: string[] = [];
  const kept = new Map<string, LayoutDto_Deserialize>();
  const deps: WorkspaceDeps = {
    save: async (name, layout) => {
      kept.set(name, layout);
      seen.push(`save ${name}`);
      return null;
    },
    open: async (name) => {
      const layout = kept.get(name);
      return layout === undefined
        ? `There's no workspace “${name}” any more.`
        : (layout as LayoutDto_Serialize);
    },
    remove: async (name) => {
      kept.delete(name);
      seen.push(`delete ${name}`);
      return null;
    },
    currentLayout: () => shown,
    restoreLayout: (layout) =>
      seen.push(`restore ${layout.panes[0]?.tab[0]?.place}`),
    notify: (message) => seen.push(`say ${message}`),
    ...over,
  };
  return { seen, kept, deps };
}

test("a workspace's name must say something and fit", () => {
  expect(workspaceNameProblem("  ")).toBe("Type a name for the workspace.");
  expect(workspaceNameProblem("x".repeat(101))).toBe(
    "A workspace's name can be at most 100 characters.",
  );
  expect(workspaceNameProblem(" work ")).toBeNull();
});

test("saving under a name that's taken replaces that one, in any case", () => {
  expect(replacesWorkspace(" Work", ["work", "home"])).toBe("work");
  expect(replacesWorkspace("photos", ["work"])).toBeNull();
});

test("save then open puts the window tab back as it was saved", async () => {
  const { seen, kept, deps } = fake();
  expect(await saveWorkspaceAs(" work ", deps)).toBeNull();
  expect(kept.get("work")).toEqual(shown);
  await openWorkspaceNamed("work", deps);
  expect(seen).toEqual([
    "save work",
    "say Saved the workspace “work”.",
    "restore C:\\src",
  ]);
});

test("a name that won't do, or a refused save, is the dialog's to show", async () => {
  const { seen, deps } = fake({ save: async () => "The disk is full." });
  expect(await saveWorkspaceAs("", deps)).toBe(
    "Type a name for the workspace.",
  );
  expect(await saveWorkspaceAs("work", deps)).toBe("The disk is full.");
  expect(seen).toEqual([]);
});

test("a workspace gone since says so, and delete keeps the others", async () => {
  const { seen, kept, deps } = fake();
  await saveWorkspaceAs("work", deps);
  await saveWorkspaceAs("home", deps);
  await openWorkspaceNamed("photos", deps);
  await deleteWorkspaceNamed("home", deps);
  expect([...kept.keys()]).toEqual(["work"]);
  expect(seen.slice(4)).toEqual([
    "say There's no workspace “photos” any more.",
    "delete home",
    "say Deleted the workspace “home”.",
  ]);
});
