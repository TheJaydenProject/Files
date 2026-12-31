import { commands } from "../../bindings";
import type {
  WorkspaceControls,
  WorkspaceMode,
} from "../../commands/workspace-commands";
import { setOverlay } from "../../overlay";
import { frameControls } from "./active-frame";
import type { WorkspaceDeps } from "./workspaces";

/** What the workspace dialog shows: its mode, the names kept, and how many entries in
 * state.toml didn't read (13A fix X28). */
export interface WorkspaceAsk {
  mode: WorkspaceMode;
  names: string[];
  unread: number;
}

let ask: WorkspaceAsk | null = null;

export function workspaceAskNow(): WorkspaceAsk | null {
  return ask;
}

/** Opens the workspace dialog in `mode`, with the names kept now. */
export const workspaceControls: WorkspaceControls = {
  ask: (mode) => {
    void commands.workspaceList().then(({ names, unread }) => {
      ask = { mode, names, unread };
      setOverlay("workspace");
    });
  },
};

/** Files' own: Rust keeps the workspaces, the frame shown gives and takes the layout. */
export function filesWorkspaceDeps(notify: (m: string) => void): WorkspaceDeps {
  return {
    save: async (name, layout) => {
      const result = await commands.workspaceSave({ name, layout });
      return result.status === "ok" ? null : result.error.message;
    },
    open: async (name) => {
      const result = await commands.workspaceOpen(name);
      return result.status === "ok" ? result.data : result.error.message;
    },
    remove: async (name) => {
      const result = await commands.workspaceDelete(name);
      return result.status === "ok" ? null : result.error.message;
    },
    currentLayout: () => frameControls.currentLayout(),
    restoreLayout: (layout) => frameControls.restoreLayout(layout),
    notify,
  };
}
