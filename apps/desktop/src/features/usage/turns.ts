/**
 * Turns per key (a tab): the commands that answer them run off the window's thread, so
 * answers can cross on the way back, and only the latest ask's answer counts.
 */
export class Turns {
  private readonly last = new Map<number, number>();

  /** A new ask for `key`: its turn. */
  begin(key: number): number {
    const turn = (this.last.get(key) ?? 0) + 1;
    this.last.set(key, turn);
    return turn;
  }

  /** No later ask for `key` came since `turn`. */
  isLatest(key: number, turn: number): boolean {
    return this.last.get(key) === turn;
  }
}
