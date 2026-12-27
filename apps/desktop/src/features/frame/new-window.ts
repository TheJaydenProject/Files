import { commands } from "../../bindings";
import { tellProblem } from "../ops/confirm";

/**
 * New window (the main menu): another window with both panes at home. When it doesn't
 * open, a problem dialog says why, with OK (DESIGN Part II `palette.problem`).
 */
export async function openNewWindow(): Promise<void> {
  const result = await commands.windowNewWithTab({
    layout: {
      frame: { source: 0, split: 0.5, tree: true },
      panes: [
        { tab: [], active: 0 },
        { tab: [], active: 0 },
      ],
    },
    x: null,
    y: null,
  });
  if (result.status === "error") await tellProblem(result.error.message);
}
