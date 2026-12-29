import type { Row_Serialize, WindowDto_Serialize } from "../../bindings";

/** Read access to the cached rows; a new object after every change, for React. */
export interface RowsView {
  row(index: number): Row_Serialize | undefined;
  /** Whether the row comes from the current version, not one kept on screen meanwhile. */
  isFresh(index: number): boolean;
}

/**
 * The rows fetched for one tab's current listing version. Answers can arrive out of
 * order (fast typing in the quick filter); a window older than the newest version
 * seen is dropped, so stale rows never overwrite newer ones.
 */
export class ListingCache {
  #version = -1;
  #rows = new Map<number, Row_Serialize>();
  /** Rows of earlier versions of the same listing, shown until their rows come again. */
  #shown = new Map<number, Row_Serialize>();
  #view: RowsView = this.#makeView();

  get version(): number {
    return this.#version;
  }

  /**
   * The rows as they are now. Its identity changes whenever the rows do, so a
   * component that reads rows through it renders again (final review I-4).
   */
  view(): RowsView {
    return this.#view;
  }

  /** False, and ignored, when the window is older than the newest version seen. */
  accept(w: WindowDto_Serialize): boolean {
    if (w.version < this.#version) return false;
    // A version no delta has named yet may be another folder's, so nothing is kept.
    this.reset(w.version);
    w.rows.forEach((row, i) => {
      this.#rows.set(w.firstRow + i, row);
    });
    this.#view = this.#makeView();
    return true;
  }

  row(index: number): Row_Serialize | undefined {
    return this.#rows.get(index) ?? this.#shown.get(index);
  }

  isFresh(index: number): boolean {
    return this.#rows.has(index);
  }

  /**
   * The rows on screen stay there, but every one is asked for again: the window wants
   * other cells (the columns changed).
   */
  stale(): void {
    this.#shown = new Map([...this.#shown, ...this.#rows]);
    this.#rows = new Map();
    this.#view = this.#makeView();
  }

  /**
   * A newer version clears the cached rows; an older or equal one changes nothing.
   * True when it cleared them. With `keepShown` (the same folder changed, sorted or
   * filtered) the rows on screen stay there until the new ones arrive, so a change
   * never blanks the list (final review M-5); another folder's listing starts empty.
   */
  reset(version: number, keepShown = false): boolean {
    if (version <= this.#version) return false;
    this.#version = version;
    this.#shown = keepShown
      ? new Map([...this.#shown, ...this.#rows])
      : new Map<number, Row_Serialize>();
    this.#rows = new Map();
    this.#view = this.#makeView();
    return true;
  }

  #makeView(): RowsView {
    const rows = this.#rows;
    const shown = this.#shown;
    return {
      row: (index) => rows.get(index) ?? shown.get(index),
      isFresh: (index) => rows.has(index),
    };
  }
}
