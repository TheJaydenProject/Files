import { type Command, registerCommand } from "../../commands/registry";
import type { Confirmation } from "../ops/confirm";

/** What the main window's Link commands do; main.tsx gives the real ones. */
export interface LinkActions {
  ask(question: Confirmation): Promise<boolean>;
  setServe(on: boolean): Promise<void>;
  disconnect(): Promise<void>;
  openSettings(): void;
}

/** What Files asks before a link turns server mode on (DESIGN B-11). Any web page can
 * open the link, so the question is guarded: Cancel has the focus (K4). */
export const SERVE_ON_QUESTION: Confirmation = {
  message: "Turn on Link server mode?",
  detail:
    "A link asked Files to. Other PCs could then ask to see and drive this PC, and Files asks you about each one you haven't allowed always.",
  confirm: "Turn on",
  guarded: true,
};

/**
 * The commands that `files-app://` links and the tray run in the main window (DESIGN 7.5):
 * turning server mode on asks first, since any web page can open a link; turning it off
 * and disconnecting act at once. None is in the palette: Settings, Link holds the same.
 */
export function registerLinkActions(actions: LinkActions): void {
  const add = (command: Omit<Command, "on" | "areas" | "palette">) =>
    registerCommand({
      on: "window",
      areas: ["main"],
      palette: false,
      ...command,
    });
  add({
    id: "link.serve-on",
    title: "Turn on Link server mode…",
    run: async () => {
      if (await actions.ask(SERVE_ON_QUESTION)) await actions.setServe(true);
    },
  });
  add({
    id: "link.serve-off",
    title: "Turn off Link server mode",
    run: () => actions.setServe(false),
  });
  add({
    id: "link.disconnect",
    title: "Disconnect the PC viewing this one",
    run: () => actions.disconnect(),
  });
  add({
    id: "link.settings",
    title: "Link settings…",
    run: () => actions.openSettings(),
  });
}
