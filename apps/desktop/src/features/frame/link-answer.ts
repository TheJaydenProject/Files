import type { LinkAnswer_Serialize as LinkAnswer } from "../../bindings";
import { getCommand, titleOf } from "../../commands/registry";
import { frameControls, whenFrameMounted } from "./active-frame";

/** What the window in front does with what a link or a later launch handed it. */
export interface LinkHandlers {
  runCommand(id: string, args: unknown): void;
  openTab(folder: string, name: string | null): void;
  connectLink(id: string): void;
  notify(message: string): void;
}

/**
 * Does what a files-app link or a later launch (`--run`, `--open-tab`, `--select`,
 * B-37) asks: a command runs as the palette would run it, so one that can't run now
 * says why instead.
 */
export function takeLinkAnswer(link: LinkAnswer, to: LinkHandlers): void {
  switch (link.kind) {
    case "command": {
      const command = getCommand(link.id);
      if (command === undefined) {
        to.notify(`Files has no command “${link.id}”.`);
        return;
      }
      const ctx = { area: "main" } as const;
      if (command.enabled?.(ctx) === false) {
        const why = command.why?.(ctx);
        to.notify(
          `${titleOf(command, ctx)} can't run now${why === undefined ? "." : `: ${why}`}`,
        );
        return;
      }
      if (link.args === null) {
        to.runCommand(link.id, undefined);
        return;
      }
      let args: unknown;
      try {
        args = JSON.parse(link.args);
      } catch {
        to.notify(`The arguments for ${link.id} aren't JSON.`);
        return;
      }
      to.runCommand(link.id, args);
      return;
    }
    case "openTab":
      to.openTab(link.folder, link.name);
      return;
    case "connectLink":
      to.connectLink(link.id);
      return;
    case "notice":
      to.notify(link.message);
  }
}

/**
 * `folder` in a new tab beside the source pane's, the cursor on `name` when given; a
 * window still starting (Files started by the launch) opens it once its frame mounts.
 */
export function openTabAt(folder: string, name: string | null): void {
  whenFrameMounted(() => frameControls.openTabAt(folder, name));
}
