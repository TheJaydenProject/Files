import { type RefObject, useEffect } from "react";

const FOCUSABLE =
  'button, input, select, textarea, a[href], [tabindex]:not([tabindex="-1"])';

/** The dialog's Tab stops in order; a radio group is one stop, its checked radio. */
function tabStops(dialog: HTMLElement): HTMLElement[] {
  return [...dialog.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((el) => {
    if (el.matches(":disabled") || el.tabIndex < 0) return false;
    if (!(el instanceof HTMLInputElement) || el.type !== "radio" || !el.name) {
      return true;
    }
    const group = [
      ...dialog.querySelectorAll<HTMLInputElement>(
        `input[type="radio"][name="${CSS.escape(el.name)}"]`,
      ),
    ];
    return el === (group.find((r) => r.checked) ?? group[0]);
  });
}

/**
 * Shows a <dialog> as modal while the component is mounted, puts focus on `initial`
 * (showModal alone picks the first control, and React's autoFocus never reaches it),
 * keeps Tab cycling through every control inside the dialog, and gives focus back on
 * close.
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
    // Tab past the last control lands on the inert page behind, an invisible stop:
    // wrap to the first control instead, and Shift+Tab past the first to the last.
    let tab: "forward" | "backward" | null = null;
    const noteTab = (e: KeyboardEvent) => {
      if (e.key === "Tab") tab = e.shiftKey ? "backward" : "forward";
    };
    const forgetTab = () => {
      tab = null;
    };
    const keepFocusInside = () => {
      const direction = tab;
      setTimeout(() => {
        if (!dialog.open || dialog.contains(document.activeElement)) return;
        const stops = tabStops(dialog);
        let target: HTMLElement | null | undefined = initialRef.current;
        if (direction === "forward") target = stops[0];
        if (direction === "backward") target = stops.at(-1);
        (target ?? initialRef.current)?.focus();
      }, 0);
    };
    dialog.addEventListener("keydown", noteTab);
    dialog.addEventListener("pointerdown", forgetTab);
    dialog.addEventListener("focusout", keepFocusInside);
    return () => {
      dialog.removeEventListener("keydown", noteTab);
      dialog.removeEventListener("pointerdown", forgetTab);
      dialog.removeEventListener("focusout", keepFocusInside);
      dialog.close();
      returnFocus?.focus();
    };
  }, [dialogRef, initialRef]);
}
