import { useEffect, useRef, useState } from "react";
import { useModalDialog } from "../../components/use-modal-dialog";
import {
  answerConfirmation,
  answerOther,
  type Confirmation,
  firstAnswer,
  isCareful,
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
 * which has the focus; Esc and Cancel say no. A question whose yes loses work (the quit
 * question), or one raised from outside Files (a web page's link), starts on Cancel
 * instead, and its yes takes a deliberate press: no held key, no click begun before it
 * showed, and once only (review H9, Link's K4).
 */
export function ConfirmQuestion({ question }: { question: Confirmation }) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const yesRef = useRef<HTMLButtonElement>(null);
  const cancelRef = useRef<HTMLButtonElement>(null);
  const startsOnCancel = firstAnswer(question) === "cancel";
  const isGuarded = isCareful(question);
  useModalDialog(dialogRef, startsOnCancel ? cancelRef : yesRef);
  const [isAnswered, setIsAnswered] = useState(false);
  // When it showed: a press from before then answers nothing.
  const shownAt = useRef(Number.POSITIVE_INFINITY);
  useEffect(() => {
    shownAt.current = clockMs();
  }, []);
  const sayYes = () => {
    const press = {
      isRepeat: false,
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
      aria-describedby={
        question.items === undefined
          ? "confirm-detail"
          : "confirm-detail confirm-items"
      }
      data-keeps-keys
      onKeyDown={(e) => {
        // The dialog is modal: the window's own keys wait for it.
        e.stopPropagation();
        // A held key presses the focused button again and again: only its first press
        // answers a careful question.
        if (isGuarded && e.repeat && e.key === "Enter") e.preventDefault();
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
      {question.items !== undefined && (
        <ul id="confirm-items" className="job-question-items">
          {question.items.map((item) => (
            <li key={item}>{item}</li>
          ))}
        </ul>
      )}
      <div className="job-question-buttons">
        <button
          ref={yesRef}
          type="button"
          className="button"
          data-default={startsOnCancel ? undefined : ""}
          disabled={isAnswered}
          onClick={sayYes}
        >
          {question.confirm}
        </button>
        {question.other !== undefined && (
          <button type="button" className="button" onClick={answerOther}>
            {question.other}
          </button>
        )}
        {question.isNotice !== true && (
          <button
            ref={cancelRef}
            type="button"
            className="button"
            data-default={startsOnCancel ? "" : undefined}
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
