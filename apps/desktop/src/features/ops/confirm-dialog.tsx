import { useEffect, useRef, useState } from "react";
import { useModalDialog } from "../../components/use-modal-dialog";
import {
  answerConfirmation,
  type Confirmation,
  focusesCancel,
  mayConfirm,
  usePendingConfirmation,
} from "./confirm";
import "./ops.css";

/** The open yes-or-no question, if any. */
export function ConfirmDialog() {
  const question = usePendingConfirmation();
  if (question === null) return null;
  return <ConfirmQuestion question={question} />;
}

/** The monotonic clock, read in effects and handlers only, never while rendering. */
function clockMs(): number {
  return performance.now();
}

/**
 * Asked before a delete (DESIGN Part II `ops.confirm`): Enter takes the yes button,
 * which has the focus; Esc and Cancel say no. A guarded question (one a web page's link
 * raised) starts on Cancel instead, and its yes takes no press made too soon, held down
 * or twice.
 */
function ConfirmQuestion({ question }: { question: Confirmation }) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const yesRef = useRef<HTMLButtonElement>(null);
  const cancelRef = useRef<HTMLButtonElement>(null);
  const isGuarded = focusesCancel(question);
  useModalDialog(dialogRef, isGuarded ? cancelRef : yesRef);
  const [isAnswered, setIsAnswered] = useState(false);
  // When it showed: a press from before then, or a moment after, answers nothing.
  const shownAt = useRef(Number.POSITIVE_INFINITY);
  useEffect(() => {
    shownAt.current = clockMs();
  }, []);
  const sayYes = (isRepeat: boolean) => {
    const press = {
      isRepeat,
      shownMs: clockMs() - shownAt.current,
      isAnswered,
    };
    if (!mayConfirm(question, press)) return;
    setIsAnswered(true);
    answerConfirmation(true);
  };
  return (
    <dialog
      ref={dialogRef}
      className="job-question"
      aria-labelledby="confirm-message"
      aria-describedby="confirm-detail"
      onKeyDown={(e) => {
        // The dialog is modal: the window's own keys wait for it.
        e.stopPropagation();
        // A held Enter or Space never presses a guarded question's buttons again.
        if (isGuarded && e.repeat) e.preventDefault();
      }}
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
          data-default={isGuarded ? undefined : true}
          onClick={() => sayYes(false)}
        >
          {question.confirm}
        </button>
        {question.isNotice !== true && (
          <button
            ref={cancelRef}
            type="button"
            className="button"
            data-default={isGuarded ? true : undefined}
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
