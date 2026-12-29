// What the Recycle Bin's pane says (B-17).

/** Restore's words once it's done: how many items went back, then why any stayed. */
export function restoredWords(
  restored: number,
  problems: readonly string[],
): string {
  const back =
    restored === 0
      ? []
      : [`Restored ${restored} ${restored === 1 ? "item" : "items"}.`];
  return [...back, ...problems].join(" ");
}
