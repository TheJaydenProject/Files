import { expect, test } from "bun:test";
import type { GitBadge } from "../../bindings";
import { gitLook } from "./git-badge";

test("each git state has Part II's mark and its words", () => {
  const states: GitBadge[] = [
    "clean",
    "untracked",
    "modified",
    "staged",
    "conflict",
  ];
  expect(states.map((s) => [gitLook(s).mark, gitLook(s).words])).toEqual([
    ["✓", "Clean"],
    ["?", "Untracked"],
    ["M", "Changed"],
    ["S", "Staged"],
    ["!", "In conflict"],
  ]);
});
