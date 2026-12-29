// What the compare commands do (DESIGN B-15): the Compare dialog on the left and right
// panes' folders.
import type { CompareControls } from "../../commands/compare-commands";
import { setOverlay } from "../../overlay";
import { frameControls } from "../frame/active-frame";
import { activePane } from "../panes/active-pane";
import { pairProblem } from "./compare-model";

/** The folders the open Compare dialog compares, and what it was opened for. */
export interface CompareStart {
  left: string;
  right: string;
  mode: "compare" | "sync";
}

let start: CompareStart | null = null;

export function compareStartNow(): CompareStart | null {
  return start;
}

export const compareControls: CompareControls = {
  canCompare: () => {
    const { left, right } = frameControls.panePlaces();
    return pairProblem(left, right) === null;
  },
  open: (mode) => {
    const { left, right } = frameControls.panePlaces();
    const problem = pairProblem(left, right);
    if (problem !== null || left === null || right === null) {
      activePane()?.notice(problem ?? "");
      return;
    }
    start = { left, right, mode };
    setOverlay("compare");
  },
};
