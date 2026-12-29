import type {
  Row_Serialize,
  SelectChange_Deserialize,
  SelectedCounts,
} from "../../bindings";

/**
 * The window's part of a pane's selection. Rust keeps which rows are chosen (DESIGN
 * D-13); the window keeps the cursor, so it decides what each key asks of Rust.
 */
export interface Selecting {
  /** Where Shift+movement extends from: the row of the last plain move, click or Space. */
  anchor: number;
  /** Whether rows were chosen; until then the cursor's row is the selection, as in Explorer. */
  isChosen: boolean;
}

export const FOLLOWING: Selecting = { anchor: 0, isChosen: false };

export type SelectAction =
  /** The cursor moved from row `from` to `to`: plainly, extending (Shift), or keeping the selection (Ctrl). */
  | { type: "move"; how: "plain" | "extend" | "keep"; from: number; to: number }
  /** Space on the cursor's row, or Ctrl+click on a row. */
  | { type: "toggle"; row: number; cursor: number }
  | { type: "all" }
  | { type: "clear" }
  | { type: "invert"; cursor: number }
  /** A new listing, which Rust starts with the cursor's row as the selection. */
  | { type: "reset"; cursor: number };

/** The selection after `a`, and the change to ask Rust for (null: nothing to ask). */
export function selectionReducer(
  s: Selecting,
  a: SelectAction,
): { next: Selecting; ask: SelectChange_Deserialize | null } {
  const chosen = (anchor: number): Selecting => ({ anchor, isChosen: true });
  switch (a.type) {
    case "move":
      switch (a.how) {
        case "plain":
          return {
            next: { anchor: a.to, isChosen: false },
            ask: s.isChosen ? { kind: "followCursor" } : null,
          };
        case "extend": {
          // Following the cursor, the range starts where the cursor was.
          const anchor = s.isChosen ? s.anchor : a.from;
          return {
            next: chosen(anchor),
            ask: { kind: "range", from: anchor, to: a.to },
          };
        }
        case "keep":
          return {
            next: chosen(s.isChosen ? s.anchor : a.from),
            ask: s.isChosen ? null : { kind: "keep", cursor: a.from },
          };
      }
      break;
    case "toggle":
      return {
        next: chosen(a.row),
        ask: { kind: "toggle", row: a.row, cursor: a.cursor },
      };
    case "all":
      return { next: chosen(s.anchor), ask: { kind: "all" } };
    case "clear":
      return { next: chosen(s.anchor), ask: { kind: "clear" } };
    case "invert":
      return {
        next: chosen(s.anchor),
        ask: { kind: "invert", cursor: a.cursor },
      };
    case "reset":
      return { next: { anchor: a.cursor, isChosen: false }, ask: null };
  }
}

const NOTHING: SelectedCounts = { folders: 0, files: 0, bytes: 0 };

/**
 * What the status line counts as selected: the cursor's row while nothing is chosen,
 * else Rust's counts (nothing yet, until they arrive).
 */
export function selectedCounts(
  isChosen: boolean,
  cursorRow:
    | (Pick<Row_Serialize, "isDir" | "size"> &
        Partial<Pick<Row_Serialize, "group">>)
    | undefined,
  fromRust: SelectedCounts | null,
): SelectedCounts {
  if (isChosen) return fromRust ?? NOTHING;
  // A group's header stands for no file.
  if (cursorRow === undefined || cursorRow.group) return NOTHING;
  return cursorRow.isDir
    ? { folders: 1, files: 0, bytes: 0 }
    : { folders: 0, files: 1, bytes: cursorRow.size ?? 0 };
}
