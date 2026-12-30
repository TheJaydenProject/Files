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
 * What the terminal sends, held until the shell's id is known: the console asks where
 * the cursor is (ESC [6n) before terminal_open returns, and waits for the answer.
 */
export function inputGate(send: (id: number, data: string) => void): {
  type(data: string): void;
  open(id: number): void;
} {
  let shell: number | null = null;
  const held: string[] = [];
  return {
    type: (data) => {
      if (shell === null) held.push(data);
      else send(shell, data);
    },
    open: (id) => {
      shell = id;
      if (held.length > 0) send(id, held.splice(0).join(""));
    },
  };
}

/** The panel's height, keeping at least 160 px of panes above it. */
export function panelHeight(px: number, windowHeight: number): number {
  return Math.round(Math.max(80, Math.min(px, windowHeight - 160)));
}
