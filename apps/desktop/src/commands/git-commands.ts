import { registerCommand } from "./registry";

/** What the git command asks of the window. */
export interface GitControls {
  /** `git.show`: badges, the Git column's state and the branch in the status line. */
  shows(): boolean;
  toggleShows(): void;
}

/**
 * "Show git state" (DESIGN Part II "Git overlays", `git.show`): the View menu's first
 * item, and in the palette.
 */
export function registerGitCommands(controls: GitControls): void {
  registerCommand({
    id: "git.show",
    on: "window",
    areas: ["main"],
    title: "Show git state",
    menus: [{ area: "view", group: "git", order: 10 }],
    lit: () => controls.shows(),
    run: () => controls.toggleShows(),
  });
}
