import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import type {
  Answer,
  JobId,
  Question_Serialize as Question,
} from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import { useNow } from "../../lib/use-now";
import { answerJob, cancelJob, useJobs } from "./jobs";
import { LinksDialog, MissingTargetDialog } from "./links-dialog";
import { NameMapDialog } from "./name-map-dialog";
import {
  ANSWERS,
  answersFor,
  bigUnpackWords,
  clashKey,
  defaultAnswer,
  describeSide,
  mayAnswer,
} from "./ops-model";
import "./ops.css";

/** The monotonic clock, read in effects and handlers only, never while rendering. */
function clockMs(): number {
  return performance.now();
}

/** The question of the oldest job waiting for an answer, if any. */
export function JobQuestion() {
  const jobs = useJobs();
  const waiting = [...jobs.values()].find(
    (p) => p.state === "waitingForAnswer" && p.question !== null,
  );
  if (waiting === undefined || waiting.question === null) return null;
  const key = `${waiting.job}:${waiting.seq}`;
  if (waiting.question.kind === "names") {
    return (
      <NameMapDialog
        key={key}
        job={waiting.job}
        seq={waiting.seq}
        question={waiting.question}
      />
    );
  }
  if (waiting.question.kind === "links") {
    return (
      <LinksDialog
        key={key}
        job={waiting.job}
        seq={waiting.seq}
        question={waiting.question}
      />
    );
  }
  if (waiting.question.kind === "missingTarget") {
    return (
      <MissingTargetDialog
        key={key}
        job={waiting.job}
        seq={waiting.seq}
        question={waiting.question}
      />
    );
  }
  // A new question starts a new dialog, with "for all" unticked again.
  return (
    <QuestionDialog
      key={key}
      job={waiting.job}
      seq={waiting.seq}
      question={waiting.question}
    />
  );
}

interface QuestionDialogProps {
  job: JobId;
  /** The progress that carried the question: the answer names it. */
  seq: number;
  question: Exclude<Question, { kind: "names" | "links" | "missingTarget" }>;
}

/**
 * A clash or a failure during a copy or move (DESIGN Part II `ops.ask:<job>`), or an
 * archive too big to extract unasked: the two sides or the words, a button per answer
 * that fits with its single-key accelerator, and "for all remaining". Enter takes the
 * default answer; Esc cancels the job, as Cancel does in a Windows dialog.
 */
export function QuestionDialog({ job, seq, question }: QuestionDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const defaultRef = useRef<HTMLButtonElement>(null);
  const [forAll, setForAll] = useState(false);
  const now = useNow();

  useModalDialog(dialogRef, defaultRef);

  const answers = answersFor(question);
  const fallback = defaultAnswer(question);
  const [isAnswered, setIsAnswered] = useState(false);
  // When it showed; a press from before then (or a moment after) answers nothing.
  const shownAt = useRef(Number.POSITIVE_INFINITY);
  useEffect(() => {
    shownAt.current = clockMs();
  }, []);
  const choose = (answer: Answer, isRepeat: boolean) => {
    const press = {
      isRepeat,
      shownMs: clockMs() - shownAt.current,
      isAnswered,
    };
    if (!mayAnswer(press)) return;
    setIsAnswered(true);
    answerJob(job, seq, answer, forAll);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDialogElement>) => {
    // The dialog is modal: the window's own keys and quick filter wait for it.
    e.stopPropagation();
    if (e.ctrlKey || e.altKey || e.metaKey || e.nativeEvent.isComposing) return;
    const answer = clashKey(e.key);
    if (answer !== null && answers.includes(answer)) {
      e.preventDefault();
      choose(answer, e.repeat);
    }
  };

  const titleId = `job-question-${job}`;
  const big =
    question.kind === "bigUnpack"
      ? bigUnpackWords(question.archive, question.total, question.ratio)
      : null;
  return (
    <dialog
      ref={dialogRef}
      className="job-question"
      aria-labelledby={titleId}
      onKeyDown={onKeyDown}
      onCancel={(e) => {
        e.preventDefault();
        cancelJob(job);
      }}
    >
      <h2 id={titleId} className="job-question-title">
        {question.kind === "clash"
          ? `“${question.source.name}” is already there`
          : question.kind === "failed"
            ? `There's a problem with “${question.item}”`
            : big?.title}
      </h2>
      {question.kind === "clash" ? (
        <dl className="job-question-sides">
          <dt>Coming in</dt>
          <dd>{describeSide(question.source, now)}</dd>
          <dt>Already there</dt>
          <dd>{describeSide(question.target, now)}</dd>
        </dl>
      ) : (
        <p className="job-question-message">
          {question.kind === "failed" ? question.error.message : big?.message}
        </p>
      )}
      <label className="job-question-all">
        <input
          type="checkbox"
          checked={forAll}
          onChange={(e) => setForAll(e.target.checked)}
        />
        {question.kind === "clash"
          ? "For all remaining clashes"
          : question.kind === "failed"
            ? "For all remaining problems"
            : "For all remaining archives"}
      </label>
      <div className="job-question-buttons">
        {ANSWERS.filter((a) => answers.includes(a.answer)).map(
          ({ answer, label, key }) => (
            <button
              key={answer}
              ref={answer === fallback ? defaultRef : undefined}
              type="button"
              className="button"
              data-default={answer === fallback || undefined}
              aria-keyshortcuts={key}
              disabled={isAnswered}
              onClick={() => choose(answer, false)}
            >
              <Accelerated label={label} letter={key} />
            </button>
          ),
        )}
        <button
          type="button"
          className="button"
          aria-keyshortcuts="Escape"
          onClick={() => cancelJob(job)}
        >
          Cancel job
        </button>
      </div>
    </dialog>
  );
}

/** The label with its accelerator letter underlined, as Windows marks access keys. */
function Accelerated({ label, letter }: { label: string; letter: string }) {
  const at = label.toUpperCase().indexOf(letter);
  if (at < 0) return label;
  return (
    <>
      {label.slice(0, at)}
      <u>{label[at]}</u>
      {label.slice(at + 1)}
    </>
  );
}
