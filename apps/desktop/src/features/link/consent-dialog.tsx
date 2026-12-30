import { type Ref, useEffect, useRef, useState } from "react";
import { type ConsentQuestionDto, commands, events } from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import { mayAnswer } from "../ops/ops-model";
import { groupedFingerprint } from "./fingerprint";
import "../palette/palette.css";
import "../remote/remote.css";

/** The consent question as DESIGN 7.9 words it. */
export function consentQuestion(name: string, fingerprint: string): string {
  return `${name} (${groupedFingerprint(fingerprint)}) wants to see and drive this PC.`;
}

type Choice = "once" | "always" | "deny";

/** The question and its three answers; Deny takes the focus, so a stray Enter refuses. */
export function ConsentQuestion({
  question,
  onAnswer,
  denyRef,
}: {
  question: ConsentQuestionDto;
  onAnswer(choice: Choice): void;
  denyRef?: Ref<HTMLButtonElement>;
}) {
  return (
    <>
      <p id="consent-title" className="question-title">
        {consentQuestion(question.name, question.fingerprint)}
      </p>
      <p id="consent-detail" className="palette-empty">
        Compare the fingerprint with Settings, Link on that PC first. Always
        lets it in without asking from now on; Settings, Link can forget it.
      </p>
      <div className="connect-buttons">
        <button
          type="button"
          className="connect-button"
          onClick={() => onAnswer("once")}
        >
          Allow once
        </button>
        <button
          type="button"
          className="connect-button"
          onClick={() => onAnswer("always")}
        >
          Always
        </button>
        <button
          ref={denyRef}
          type="button"
          className="connect-button connect-button-main"
          onClick={() => onAnswer("deny")}
        >
          Deny
        </button>
      </div>
    </>
  );
}

/**
 * The host's consent question (DESIGN 7.9, Review Focus 2): the oldest waiting one, over
 * the window, until it is answered or the other PC stops waiting.
 */
export function ConsentDialog() {
  const [questions, setQuestions] = useState<ConsentQuestionDto[]>([]);
  useEffect(() => {
    const refresh = () => void commands.linkConsentPending().then(setQuestions);
    refresh();
    const unlisten = events.linkConsentAsked.listen(refresh);
    return () => {
      void unlisten.then((stop) => stop());
    };
  }, []);
  const question = questions[0];
  if (question === undefined) return null;
  return (
    <ConsentAsk
      key={question.id}
      question={question}
      onDone={() => void commands.linkConsentPending().then(setQuestions)}
    />
  );
}

/** The monotonic clock, read in effects and handlers only, never while rendering. */
function clockMs(): number {
  return performance.now();
}

function ConsentAsk({
  question,
  onDone,
}: {
  question: ConsentQuestionDto;
  onDone(): void;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const denyRef = useRef<HTMLButtonElement>(null);
  const [isAnswered, setIsAnswered] = useState(false);
  // When it showed: a key pressed before then, or held down, never lets a PC in.
  const shownAt = useRef(Number.POSITIVE_INFINITY);
  useEffect(() => {
    shownAt.current = clockMs();
  }, []);
  useModalDialog(dialogRef, denyRef);
  const answer = (choice: Choice, isRepeat = false) => {
    const press = {
      isRepeat,
      shownMs: clockMs() - shownAt.current,
      isAnswered,
    };
    // Deny always goes through: it can't hurt.
    if (choice !== "deny" && !mayAnswer(press)) return;
    setIsAnswered(true);
    void commands
      .linkConsentAnswer({ id: question.id, answer: choice })
      .then(onDone);
  };
  return (
    <dialog
      ref={dialogRef}
      className="palette connect-dialog"
      aria-labelledby="consent-title"
      aria-describedby="consent-detail"
      onKeyDown={(e) => {
        // Modal: the window's own keys wait for it.
        e.stopPropagation();
      }}
      onCancel={(e) => {
        e.preventDefault();
        answer("deny");
      }}
    >
      <ConsentQuestion
        question={question}
        onAnswer={(choice) => answer(choice)}
        denyRef={denyRef}
      />
    </dialog>
  );
}
