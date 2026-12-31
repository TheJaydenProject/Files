import type { InputEventDto } from "../../bindings";

/** One call for the remote PC: input events, or Ctrl+V (this PC's clipboard text, then
 * its keys). */
export type InputItem =
  | { kind: "input"; events: InputEventDto[] }
  | { kind: "paste"; events: InputEventDto[] };

/** A pointer move waiting to go: the newest replaces it. */
interface WaitingMove {
  kind: "move";
  x: number;
  y: number;
}

const BUTTON = "button:";

/** The name a held mouse button goes by among the keys held. */
export function buttonId(button: string): string {
  return `${BUTTON}${button}`;
}

/**
 * Takes the events that let go of what `held` holds, by key code or `buttonId`: only the
 * mouse buttons (the pointer went), or everything (the window lost the keyboard), and
 * forgets them.
 */
export function takeUps(
  held: Map<string, InputEventDto>,
  onlyButtons: boolean,
): InputEventDto[] {
  const ups: InputEventDto[] = [];
  for (const [id, up] of held) {
    if (onlyButtons && !id.startsWith(BUTTON)) continue;
    ups.push(up);
    held.delete(id);
  }
  return ups;
}

/**
 * The window's keyboard and mouse for the remote PC, one call at a time and in order
 * (K5): nothing is dropped but a pointer move, and a move waiting behind a slow call
 * only gives way to a newer one. A key or button let go always gets there.
 */
export class InputQueue {
  private readonly waiting: (InputItem | WaitingMove)[] = [];
  private isSending = false;
  private readonly idlers: (() => void)[] = [];
  private readonly send: (item: InputItem) => Promise<unknown>;

  constructor(send: (item: InputItem) => Promise<unknown>) {
    this.send = send;
  }

  /** Keys, buttons and the wheel: each goes. */
  push(events: InputEventDto[]): void {
    if (events.length === 0) return;
    this.waiting.push({ kind: "input", events });
    void this.pump();
  }

  /** Ctrl+V: this PC's clipboard text, then `events`. */
  paste(events: InputEventDto[]): void {
    this.waiting.push({ kind: "paste", events });
    void this.pump();
  }

  /** The pointer at (x, y) on the remote screen. */
  move(x: number, y: number): void {
    const last = this.waiting[this.waiting.length - 1];
    if (last?.kind === "move") {
      last.x = x;
      last.y = y;
    } else {
      this.waiting.push({ kind: "move", x, y });
    }
    void this.pump();
  }

  /** Resolves once everything waiting has gone. */
  idle(): Promise<void> {
    if (!this.isSending && this.waiting.length === 0) return Promise.resolve();
    return new Promise((resolve) => this.idlers.push(resolve));
  }

  private async pump(): Promise<void> {
    if (this.isSending) return;
    this.isSending = true;
    for (
      let next = this.waiting.shift();
      next !== undefined;
      next = this.waiting.shift()
    ) {
      const item: InputItem =
        next.kind === "move"
          ? {
              kind: "input",
              events: [
                {
                  kind: "mouse",
                  x: next.x,
                  y: next.y,
                  button: null,
                  down: false,
                },
              ],
            }
          : next;
      try {
        await this.send(item);
      } catch (e: unknown) {
        // A session that ended takes nothing more; what waits still goes in order.
        console.error("Link input wasn't sent:", e);
      }
    }
    this.isSending = false;
    for (const resolve of this.idlers.splice(0)) resolve();
  }
}
