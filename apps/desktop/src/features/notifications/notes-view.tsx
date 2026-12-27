import { useRef } from "react";
import { useModalDialog } from "../../components/use-modal-dialog";
import { formatDate } from "../../lib/format-date";
import { useNow } from "../../lib/use-now";
import { setOverlay } from "../../overlay";
import { clearFinished, useNotes, usePoppedNote } from "./notes";
import "./notifications.css";

/** The bell beside the main menu button (DESIGN Part II): how many notes, and the list. */
export function NotesBell() {
  const count = useNotes().length;
  return (
    <button
      type="button"
      className="titlebar-button notes-bell"
      aria-label={count > 0 ? `Notifications, ${count}` : "Notifications"}
      aria-keyshortcuts="Control+Shift+J"
      title="Notifications (Ctrl+Shift+J)"
      onClick={() => setOverlay("notes")}
    >
      {"\uE7ED"}
      {count > 0 && (
        <span className="notes-count" aria-hidden="true">
          {count > 99 ? "99+" : count}
        </span>
      )}
    </button>
  );
}

/** The newest note, popped up for `notice_seconds` at the window's corner. */
export function PoppedNote() {
  const note = usePoppedNote();
  return (
    <div className="popped-note-area" role="status" aria-live="polite">
      {note !== null && <p className="popped-note">{note.text}</p>}
    </div>
  );
}

/** Ctrl+Shift+J: every note, newest first, and "Clear finished notifications". */
export function NotesList({ onClose }: { onClose(): void }) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const notes = useNotes();
  const now = useNow(60_000);
  useModalDialog(dialogRef, closeRef);
  const hasFinished = notes.some((n) => !n.isLive);
  return (
    <dialog
      ref={dialogRef}
      className="job-question notes-list"
      aria-labelledby="notes-title"
      // The dialog is modal: the window's own keys wait for it.
      onKeyDown={(e) => e.stopPropagation()}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <h2 id="notes-title" className="job-question-title">
        Notifications
      </h2>
      {notes.length === 0 ? (
        <p className="job-question-message">No notifications.</p>
      ) : (
        <ol className="notes-items">
          {notes.map((note) => (
            <li key={note.id}>
              <span className="notes-text">{note.text}</span>
              <span className="notes-when">
                {note.isLive ? "now" : formatDate(note.at, now, "relative")}
              </span>
            </li>
          ))}
        </ol>
      )}
      <div className="job-question-buttons">
        <button
          type="button"
          className="button"
          disabled={!hasFinished}
          onClick={clearFinished}
        >
          Clear finished notifications
        </button>
        <button
          ref={closeRef}
          type="button"
          className="button"
          data-default
          aria-keyshortcuts="Escape"
          onClick={onClose}
        >
          Close
        </button>
      </div>
    </dialog>
  );
}
