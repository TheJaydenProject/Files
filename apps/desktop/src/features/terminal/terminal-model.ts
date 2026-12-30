// The terminal panel's small rules (DESIGN Part II "Terminal").

/** `terminal.size`: 14 px, Ctrl+wheel within 8 to 32, Ctrl+0 back to 14. */
export const TERMINAL_SIZE = { normal: 14, min: 8, max: 32 } as const;

/** Ctrl+wheel: a pixel bigger a notch up, smaller a notch down. */
export function sizeAfterWheel(size: number, deltaY: number): number {
  const next = deltaY < 0 ? size + 1 : deltaY > 0 ? size - 1 : size;
  return Math.min(TERMINAL_SIZE.max, Math.max(TERMINAL_SIZE.min, next));
}

/** What the shell printed: Rust sends its bytes as base64. */
export function decodeOutput(data: string): Uint8Array {
  return Uint8Array.from(atob(data), (c) => c.charCodeAt(0));
}

/** The line a panel that stays open shows when its shell ends (`terminal.close` off). */
export function exitNote(code: number | null): string {
  return code === null || code === 0
    ? "The shell ended."
    : `The shell ended (exit code ${code}).`;
}

/**
 * What the terminal sends, in order: held until the shell's id is known (the console
 * asks where the cursor is, ESC [6n, before terminal_open returns, and waits for the
 * answer), then one write at a time, what comes meanwhile going together in the next.
 */
export function inputGate(send: (id: number, data: string) => Promise<void>): {
  type(data: string): void;
  open(id: number): void;
} {
  let shell: number | null = null;
  let isSending = false;
  const held: string[] = [];
  const pump = () => {
    if (shell === null || isSending || held.length === 0) return;
    isSending = true;
    void send(shell, held.splice(0).join("")).finally(() => {
      isSending = false;
      pump();
    });
  };
  return {
    type: (data) => {
      held.push(data);
      pump();
    },
    open: (id) => {
      shell = id;
      pump();
    },
  };
}

/** A folder written as Windows compares it: case aside, no last backslash but a root's. */
const comparable = (folder: string) => {
  const lower = folder.toLowerCase();
  return /^[a-z]:\\$/.test(lower) ? lower : lower.replace(/\\+$/, "");
};

/** Two folders Windows takes as one (`C:\Work` and `c:\work\`). */
export const isSamePlace = (a: string, b: string) =>
  comparable(a) === comparable(b);

/** A folder a shell can stand in: a drive path or a share, not an archive or a place. */
const isShellFolder = (address: string) =>
  !address.includes("://") && /^([A-Za-z]:\\|\\\\[^\\])/.test(address);

/** "Terminal follows pane": where the shell should go as the pane moves; null when the
 * pane shows no folder a shell can stand in, or the one the shell is in already. */
export function terminalTarget(
  paneAddress: string,
  shellFolder: string | null,
): string | null {
  if (!isShellFolder(paneAddress)) return null;
  return shellFolder !== null && isSamePlace(paneAddress, shellFolder)
    ? null
    : paneAddress;
}

/** "Pane follows terminal": the folder the pane should open after a cd; null when the
 * pane shows it already. */
export function paneTarget(
  shellFolder: string,
  paneAddress: string,
): string | null {
  return isSamePlace(shellFolder, paneAddress) ? null : shellFolder;
}

/** `terminal.size` as used: within 8 to 32 px, 14 when it isn't a number. */
export function terminalSize(size: number): number {
  if (!Number.isFinite(size)) return TERMINAL_SIZE.normal;
  return Math.min(
    TERMINAL_SIZE.max,
    Math.max(TERMINAL_SIZE.min, Math.round(size)),
  );
}

/** Open terminal here: a shell with the integration goes to the folder; a shell
 * without it (cmd, or no PSReadLine) can only be ended and started again, which may
 * end a program running in it, so the person is asked first. */
export function openPlan(
  hasShell: boolean,
  integrated: boolean,
): "start" | "goTo" | "ask" {
  if (!hasShell) return "start";
  return integrated ? "goTo" : "ask";
}

/** A link printed in the terminal (OSC 8) that may open in the browser: http and https
 * only; null for anything else (file:, javascript:, ms-settings:...). */
export function webLink(uri: string): string | null {
  try {
    const url = new URL(uri);
    return url.protocol === "http:" || url.protocol === "https:" ? uri : null;
  } catch {
    return null;
  }
}

/** What following needs to remember: the shell's folder, a go-to on its way, whether
 * the next where answers Files' own go-to, and the pane address last acted on. */
export interface FollowState {
  shellFolder: string | null;
  goingTo: string | null;
  isOwnWhere: boolean;
  lastPaneAddress: string;
}

export type FollowEvent =
  | { kind: "where"; path: string; fs: boolean }
  | { kind: "went"; path: string }
  | { kind: "goErr" }
  | { kind: "pane"; address: string }
  | { kind: "exit" };

export type FollowAction =
  | { kind: "goTo"; folder: string }
  | { kind: "openPane"; folder: string }
  | null;

export function followStart(paneAddress: string): FollowState {
  return {
    shellFolder: null,
    goingTo: null,
    isOwnWhere: false,
    lastPaneAddress: paneAddress,
  };
}

/**
 * "Terminal follows pane" and "Pane follows terminal" (DESIGN Part II "Terminal"), as
 * a step from what happened. One go-to at a time: a pane that moves on while one is on
 * its way is followed once the answer is in, and the where that answers Files' own
 * go-to never moves the pane (so it isn't dragged back to a folder it left).
 */
export function follow(
  state: FollowState,
  event: FollowEvent,
  options: {
    followsPane: boolean;
    paneFollows: boolean;
    canGoTo: boolean;
    paneAddress: string;
  },
): { state: FollowState; action: FollowAction } {
  const none = (next: FollowState) => ({ state: next, action: null });
  switch (event.kind) {
    case "pane": {
      if (event.address === state.lastPaneAddress || state.goingTo !== null) {
        return none(state);
      }
      if (!options.followsPane || !options.canGoTo) return none(state);
      const target = terminalTarget(event.address, state.shellFolder);
      const moved = { ...state, lastPaneAddress: event.address };
      if (target === null) return none(moved);
      return {
        state: { ...moved, goingTo: target },
        action: { kind: "goTo", folder: target },
      };
    }
    case "went":
      return none({ ...state, goingTo: null, isOwnWhere: true });
    case "goErr":
      return none({ ...state, goingTo: null, isOwnWhere: false });
    case "exit":
      return none(followStart(state.lastPaneAddress));
    case "where": {
      if (!event.fs) {
        return none({ ...state, shellFolder: null, isOwnWhere: false });
      }
      const before = state.shellFolder;
      const next = { ...state, shellFolder: event.path, isOwnWhere: false };
      const isCd = before !== null && !isSamePlace(before, event.path);
      if (state.isOwnWhere || !isCd || !options.paneFollows) return none(next);
      const target = paneTarget(event.path, options.paneAddress);
      if (target === null) return none(next);
      // The pane arriving there is the shell's doing: nothing goes back.
      return {
        state: { ...next, lastPaneAddress: target },
        action: { kind: "openPane", folder: target },
      };
    }
  }
}

/** The panel's height, keeping at least 160 px of panes above it. */
export function panelHeight(px: number, windowHeight: number): number {
  return Math.round(Math.max(80, Math.min(px, windowHeight - 160)));
}
