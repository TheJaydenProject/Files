import { type RefObject, useEffect } from "react";

/**
 * Shows a <dialog> as modal while the component is mounted, puts focus on `initial`
 * (showModal alone picks the first control, and React's autoFocus never reaches it),
 * keeps Tab inside the dialog, and gives focus back on close.
 */
export function useModalDialog(
  dialogRef: RefObject<HTMLDialogElement | null>,
  initialRef: RefObject<HTMLElement | null>,
): void {
  useEffect(() => {
    const dialog = dialogRef.current;
    if (dialog === null) return;
    const returnFocus =
      document.activeElement instanceof HTMLElement
        ? document.activeElement
        : null;
    dialog.showModal();
    initialRef.current?.focus();
    // Tab past the last control lands on the inert page behind, an invisible stop.
    const keepFocusInside = () => {
      setTimeout(() => {
        if (dialog.open && !dialog.contains(document.activeElement)) {
          initialRef.current?.focus();
        }
      }, 0);
    };
    dialog.addEventListener("focusout", keepFocusInside);
    return () => {
      dialog.removeEventListener("focusout", keepFocusInside);
      dialog.close();
      returnFocus?.focus();
    };
  }, [dialogRef, initialRef]);
}
