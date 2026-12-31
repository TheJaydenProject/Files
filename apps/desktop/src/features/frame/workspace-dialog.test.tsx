import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { WorkspaceDialog } from "./workspace-dialog";
import type { WorkspaceDeps } from "./workspaces";

const deps: WorkspaceDeps = {
  save: async () => null,
  open: async () => "unused",
  remove: async () => null,
  currentLayout: () => null,
  restoreLayout: () => {},
  notify: () => {},
};

function shown(mode: "save" | "open" | "delete", names: string[], unread = 0) {
  // The markup escapes apostrophes; the words are compared as they read.
  return renderToStaticMarkup(
    <WorkspaceDialog
      ask={{ mode, names, unread }}
      deps={deps}
      onClose={() => {}}
    />,
  ).replaceAll("&#x27;", "'");
}

test("Delete's buttons say what they delete (13A fix X29)", () => {
  const html = shown("delete", ["work", "photos"]);
  expect(html).toContain('aria-label="Delete work"');
  expect(html).toContain('aria-label="Delete photos"');
  expect(shown("open", ["work"])).not.toContain('aria-label="Delete work"');
});

test("Open and Delete start on the list, not on a button that acts at once (X29)", () => {
  // A held Enter from the palette lands on the list, which does nothing with it.
  for (const mode of ["open", "delete"] as const) {
    const html = shown(mode, ["work"]);
    expect(html).toMatch(
      /<ul[^>]*tabindex="-1"[^>]*aria-label="Workspaces kept"/,
    );
  }
});

test("entries state.toml holds that don't read are said, not hidden (13A fix X28)", () => {
  expect(shown("open", [], 1)).toContain(
    "1 saved workspace in state.toml couldn't be read. Files keeps it there as it is.",
  );
  expect(shown("open", ["work"], 2)).toContain(
    "2 saved workspaces in state.toml couldn't be read. Files keeps them there as they are.",
  );
  expect(shown("open", [], 0)).toContain("No workspaces are kept yet.");
  expect(shown("open", [], 0)).not.toContain("couldn't be read");
});
