import { useRef } from "react";
import { useModalDialog } from "../../components/use-modal-dialog";
import {
  answerConfirmation,
  type Confirmation,
  usePendingConfirmation,
} from "./confirm";
import "./ops.css";

/** The open yes-or-no question, if any. */
export function ConfirmDialog() {
  const question = usePendingConfirmation();
  if (question === null) return null;
  return <ConfirmQuestion question={question} />;
}

/**
 * Asked before a delete (DESIGN Part II `ops.confirm`): Enter takes the yes button,
 * which has the focus; Esc and Cancel say no.
 */
function ConfirmQuestion({ question }: { question: Confirmation }) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const yesRef = useRef<HTMLButtonElement>(null);
  useModalDialog(dialogRef, yesRef);
  return (
    <dialog
      ref={dialogRef}
      className="job-question"
      aria-labelledby="confirm-message"
      aria-describedby="confirm-detail"
      // The dialog is modal: the window's own keys wait for it.
      onKeyDown={(e) => e.stopPropagation()}
      onCancel={(e) => {
        e.preventDefault();
        answerConfirmation(false);
      }}
    >
      <h2 id="confirm-message" className="job-question-title">
        {question.message}
      </h2>
      {question.detail !== "" && (
        <p id="confirm-detail" className="job-question-message">
          {question.detail}
        </p>
      )}
      <div className="job-question-buttons">
        <button
          ref={yesRef}
          type="button"
          className="button"
          data-default
          onClick={() => answerConfirmation(true)}
        >
          {question.confirm}
        </button>
        {question.isNotice !== true && (
          <button
            type="button"
            className="button"
            aria-keyshortcuts="Escape"
            onClick={() => answerConfirmation(false)}
          >
            {question.cancel ?? "Cancel"}
          </button>
        )}
      </div>
    </dialog>
  );
}
