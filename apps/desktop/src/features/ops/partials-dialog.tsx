import { useRef } from "react";
import { commands, type LeftPartial } from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import { formatSize } from "../../lib/format-size";
import { notify } from "../notifications/notes";
import { partialsQuestion } from "./ops-model";
import "./ops.css";

/**
 * The partial files copies left when Files last stopped before they ended (DESIGN 9.2),
 * shown once when it starts again: Delete them, or Keep them where they are.
 */
export function PartialsDialog({
  found,
  onClose,
}: {
  found: readonly LeftPartial[];
  onClose(): void;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const keepRef = useRef<HTMLButtonElement>(null);
  useModalDialog(dialogRef, keepRef);

  const deleteThem = async () => {
    const result = await commands.partialsDelete({
      paths: found.map((p) => p.path),
    });
    if (result.status === "error") notify(result.error.message);
    else {
      notify(
        result.data === 1
          ? "1 partial file deleted."
          : `${result.data} partial files deleted.`,
      );
    }
    onClose();
  };

  return (
    <dialog
      ref={dialogRef}
      className="job-question"
      aria-labelledby="partials-title"
      // The dialog is modal: the window's own keys wait for it.
      onKeyDown={(e) => e.stopPropagation()}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <h2 id="partials-title" className="job-question-title">
        Unfinished copies
      </h2>
      <p className="job-question-message">{partialsQuestion(found).message}</p>
      <ul className="held-list">
        {found.map((p) => (
          <li key={p.path}>
            {p.path} ({formatSize(p.size, 1024)})
          </li>
        ))}
      </ul>
      <div className="job-question-buttons">
        <button
          type="button"
          className="button"
          onClick={() => void deleteThem()}
        >
          Delete them
        </button>
        <button
          ref={keepRef}
          type="button"
          className="button"
          data-default
          aria-keyshortcuts="Escape"
          onClick={onClose}
        >
          Keep them
        </button>
      </div>
    </dialog>
  );
}
