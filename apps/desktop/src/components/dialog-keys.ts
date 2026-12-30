/**
 * Whether a key press is in a dialog marked `data-keeps-keys`: a question over the
 * window (ops.confirm, exit.ask) that every key waits for. A window whose keys listen
 * before the page's own (the editor's, which must beat CodeMirror) leaves such a key to
 * the dialog, as the dialog's stopPropagation does for every other window (review H8).
 */
export function isInDialogKeepingKeys(target: EventTarget | null): boolean {
  // Not `instanceof Element`: the test's page is another document.
  const element = target as Partial<Element> | null;
  return (
    typeof element?.closest === "function" &&
    element.closest("dialog[data-keeps-keys]") !== null
  );
}
