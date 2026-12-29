// What the rename dialog shows and edits (DESIGN Part II `rename.dialog`): its rules,
// and the words of its live preview.
import type {
  RenameOutcome,
  RenamePlan,
  Rule_Serialize as Rule,
} from "../../bindings";
import { isSearchAddress } from "../search/search-model";

/** A rule as the dialog edits it, with an id of its own so removing one keeps the rest. */
export interface RuleRow extends Rule {
  id: number;
}

/** A new dialog's rule: Part II's pattern with the default find (files-jobs has both). */
const FIRST_RULE: Rule = {
  find: "^(.+?)[ _-]+(.+)$",
  pattern: "{1} - {2}.{ext}",
};

/** A rule added to the list: it keeps every name until it is changed. */
const ADDED_RULE: Rule = { find: null, pattern: "{name}.{ext}" };

export function firstRows(): RuleRow[] {
  return [{ id: 1, ...FIRST_RULE }];
}

export function addRule(rows: readonly RuleRow[]): RuleRow[] {
  const id = Math.max(0, ...rows.map((r) => r.id)) + 1;
  return [...rows, { id, ...ADDED_RULE }];
}

export function removeRule(rows: readonly RuleRow[], id: number): RuleRow[] {
  return rows.filter((r) => r.id !== id);
}

/** An empty find means every name. */
export function setFind(
  rows: readonly RuleRow[],
  id: number,
  text: string,
): RuleRow[] {
  return rows.map((r) =>
    r.id === id ? { ...r, find: text === "" ? null : text } : r,
  );
}

export function setPattern(
  rows: readonly RuleRow[],
  id: number,
  text: string,
): RuleRow[] {
  return rows.map((r) => (r.id === id ? { ...r, pattern: text } : r));
}

/** The rules as Rust takes them, in order. */
export function rulesOf(rows: readonly RuleRow[]): Rule[] {
  return rows.map(({ find, pattern }) => ({ find, pattern }));
}

/**
 * Whether the pane a batch was renamed in reads again once the batch ends: search results
 * watch no folder, so they would keep the old names; a folder follows by itself.
 */
export function readsAgainAfterRenaming(address: string): boolean {
  return isSearchAddress(address);
}

/**
 * One batch per dialog: a second Enter before the first answers would run the batch
 * again (and swap a swap back). `begin` says whether this press may start it; a refusal
 * (a rule broke, nothing to rename) lets the next press try.
 */
export function startOnce(): { begin(): boolean; refused(): void } {
  let isStarted = false;
  return {
    begin: () => {
      if (isStarted) return false;
      isStarted = true;
      return true;
    },
    refused: () => {
      isStarted = false;
    },
  };
}

export function renamedCount(plan: RenamePlan): number {
  return plan.outcomes.filter((o) => o.kind === "renamed").length;
}

/** The preview's counts: "2 to rename, 1 unchanged, 1 skipped". */
export function countsLine(plan: RenamePlan): string {
  return `${renamedCount(plan)} to rename, ${plan.unchanged} unchanged, ${plan.skipped} skipped`;
}

/** What one preview row says after the item's name. */
export function outcomeText(outcome: RenameOutcome): {
  text: string;
  isSkipped: boolean;
} {
  switch (outcome.kind) {
    case "renamed":
      return { text: outcome.name, isSkipped: false };
    case "unchanged":
      return { text: "unchanged", isSkipped: false };
    case "skipped":
      return { text: `skipped: ${outcome.reason}`, isSkipped: true };
  }
}
