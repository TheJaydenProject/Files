import type { Row_Serialize, WindowDto_Serialize } from "../../bindings";

/**
 * The rows fetched for one tab's current listing version. Answers can arrive out of
 * order (fast typing in the quick filter); a window older than the newest version
 * seen is dropped, so stale rows never overwrite newer ones.
 */
export class ListingCache {
  #version = -1;
  #rows = new Map<number, Row_Serialize>();

  get version(): number {
    return this.#version;
  }

  /** False, and ignored, when the window is older than the newest version seen. */
  accept(w: WindowDto_Serialize): boolean {
    if (w.version < this.#version) return false;
    this.reset(w.version);
    w.rows.forEach((row, i) => {
      this.#rows.set(w.firstRow + i, row);
    });
    return true;
  }

  row(index: number): Row_Serialize | undefined {
    return this.#rows.get(index);
  }

  /** A newer version clears the cached rows; an older or equal one changes nothing. */
  reset(version: number): void {
    if (version <= this.#version) return;
    this.#version = version;
    this.#rows.clear();
  }
}
