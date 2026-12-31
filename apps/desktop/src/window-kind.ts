/** The editor window's label (Rust's `EDITOR`): one window holds every file. */
export const EDITOR_LABEL = "editor";

/** What a window shows, told by its label; main.tsx builds each window by it. */
export type WindowKind =
  "viewer" | "editor" | "pdf" | "book" | "link" | "panes";

export function windowKind(label: string): WindowKind {
  if (label.startsWith("viewer-")) return "viewer";
  if (label === EDITOR_LABEL) return "editor";
  if (label.startsWith("pdf-")) return "pdf";
  if (label.startsWith("book-")) return "book";
  // Link: another PC's screen (Rust labels these "link-<n>").
  if (label.startsWith("link-")) return "link";
  return "panes";
}

/** Whether the window asks its exit questions with ExitQuestions: any window but one of
 * panes ("main", "files-2"), which asks them through its own dialogs. */
export function asksWithExitQuestions(label: string): boolean {
  return windowKind(label) !== "panes";
}
