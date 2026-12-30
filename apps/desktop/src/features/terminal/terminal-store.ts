// The terminal panel's state outside React, so its commands (registered at start-up,
// before the panel exists) can change it; the main window reads it with useTerminal.

import { useSyncExternalStore } from "react";
import { askToConfirm } from "../ops/confirm";
import { activePane } from "../panes/active-pane";
import type { TerminalControls } from "./terminal-commands";
import { openPlan } from "./terminal-model";

export interface TerminalState {
  isShown: boolean;
  /** The panel's height in px. */
  height: number;
  /** The folder the next shell starts in, and a count that changes to start one. */
  start: { folder: string; count: number };
  /** A shell runs in the panel (it may be hidden). */
  hasShell: boolean;
  isFollowingPane: boolean;
  isPaneFollowing: boolean;
}

let state: TerminalState = {
  isShown: false,
  height: 260,
  start: { folder: "", count: 0 },
  hasShell: false,
  isFollowingPane: true,
  isPaneFollowing: true,
};
const listeners = new Set<() => void>();

export function getTerminal(): TerminalState {
  return state;
}

export function setTerminal(change: Partial<TerminalState>): void {
  state = { ...state, ...change };
  for (const listener of listeners) listener();
}

export function useTerminal(): TerminalState {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => state,
  );
}

/** What the mounted panel does for its commands. */
export interface TerminalPanelHandle {
  focus(): void;
  hasFocus(): boolean;
  /** Its shell has Files' integration (PowerShell with PSReadLine). */
  isIntegrated(): boolean;
  /** The shell goes to `folder`, keeping what is typed (or says why it can't). */
  goTo(folder: string): void;
}

let panel: TerminalPanelHandle | null = null;

export function setTerminalPanel(handle: TerminalPanelHandle | null): void {
  panel = handle;
}

/** Shows the panel with a new shell in `folder` (the shell before it ends). */
function startIn(folder: string): void {
  setTerminal({
    isShown: true,
    start: { folder, count: state.start.count + 1 },
  });
  requestAnimationFrame(() => panel?.focus());
}

/** Shows the panel in `folder`: a shell with the integration goes there keeping what is
 * typed; a shell without it can only start again there, which would end a program
 * running in it, so the person is asked first. */
function openIn(folder: string): void {
  const plan = openPlan(state.hasShell, panel?.isIntegrated() === true);
  if (plan === "start") {
    startIn(folder);
    return;
  }
  if (plan === "goTo") {
    setTerminal({ isShown: true });
    panel?.goTo(folder);
    requestAnimationFrame(() => panel?.focus());
    return;
  }
  void askToConfirm({
    message: "End the terminal's shell and start one in this folder?",
    detail: `${folder}\n\nA program running in the shell ends with it. This shell can't change folder for Files.`,
    confirm: "End it and open here",
    cancel: "Keep it",
  }).then((isWanted) => {
    if (isWanted) startIn(folder);
  });
}

export const terminalControls: TerminalControls = {
  isShown: () => state.isShown,
  toggle: () => {
    if (state.isShown) {
      setTerminal({ isShown: false });
      activePane()?.focusList();
      return;
    }
    // With no shell running a show starts one in the pane's folder; else it comes back.
    if (!state.hasShell) startIn(activePane()?.address() ?? "");
    else {
      setTerminal({ isShown: true });
      requestAnimationFrame(() => panel?.focus());
    }
  },
  openHere: () => openIn(activePane()?.address() ?? ""),
  openUnderCursor: () => {
    const pane = activePane();
    const folder =
      pane?.cursorIsFolder() === true ? pane.cursorPath() : pane?.address();
    openIn(folder ?? "");
  },
  focusToggle: () => {
    if (state.isShown && panel?.hasFocus() === true) {
      activePane()?.focusList();
      return;
    }
    if (!state.isShown) terminalControls.toggle();
    else panel?.focus();
  },
  followsPane: () => state.isFollowingPane,
  toggleFollowsPane: () =>
    setTerminal({ isFollowingPane: !state.isFollowingPane }),
  paneFollows: () => state.isPaneFollowing,
  togglePaneFollows: () =>
    setTerminal({ isPaneFollowing: !state.isPaneFollowing }),
};
