import { useEffect, useRef, useState } from "react";
import type { Answer, JobId } from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import { notify } from "../notifications/notes";
import { answerJob, cancelJob } from "./jobs";
import {
  type LinksQuestion,
  linksWords,
  type MissingTargetQuestion,
  missingTargetWords,
} from "./links-model";
import { mayAnswer } from "./ops-model";
import "./ops.css";

/** The monotonic clock, read in effects and handlers only, never while rendering. */
function clockMs(): number {
  return performance.now();
}

/** An answer, once, and not from a press that came before the question showed. */
function useAnswer(job: JobId, seq: number) {
  const [isAnswered, setIsAnswered] = useState(false);
  const shownAt = useRef(Number.POSITIVE_INFINITY);
  useEffect(() => {
    shownAt.current = clockMs();
  }, []);
  const choose = (answer: Answer) => {
    const press = {
      isRepeat: false,
      shownMs: clockMs() - shownAt.current,
      isAnswered,
    };
    if (!mayAnswer(press)) return;
    setIsAnswered(true);
    answerJob(job, seq, answer, false);
  };
  return { isAnswered, choose };
}

interface LinksDialogProps {
  job: JobId;
  seq: number;
  question: LinksQuestion;
}

/**
 * Links in what a copy holds, when `copying.links` says ask (Part II "Links when copying
 * between places"): Copy targets, Make links or Skip, before anything moves. Esc cancels
 * the job.
 */
export function LinksDialog({ job, seq, question }: LinksDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const firstRef = useRef<HTMLButtonElement>(null);
  const { isAnswered, choose } = useAnswer(job, seq);
  useModalDialog(dialogRef, firstRef);
  const words = linksWords(question);
  const titleId = `job-links-${job}`;
  return (
    <dialog
      ref={dialogRef}
      className="job-question"
      aria-labelledby={titleId}
      onKeyDown={(e) => e.stopPropagation()}
      onCancel={(e) => {
        e.preventDefault();
        cancelJob(job);
      }}
    >
      <h2 id={titleId} className="job-question-title">
        {words.title}
      </h2>
      <p className="job-question-message">{words.intro}</p>
      {question.links.length > 1 && (
        <ul className="job-question-message">
          {question.links.map((link) => (
            <li key={link}>{link}</li>
          ))}
          {words.more !== null && <li>{words.more}</li>}
        </ul>
      )}
      <div className="job-question-buttons">
        <button
          ref={firstRef}
          type="button"
          className="button"
          data-default
          disabled={isAnswered}
          onClick={() => choose("copyTargets")}
        >
          Copy targets
        </button>
        <button
          type="button"
          className="button"
          disabled={isAnswered}
          onClick={() => choose("makeLinks")}
        >
          Make links
        </button>
        <button
          type="button"
          className="button"
          disabled={isAnswered}
          onClick={() => choose("skip")}
        >
          Skip
        </button>
        <button type="button" className="button" onClick={() => cancelJob(job)}>
          Cancel job
        </button>
      </div>
    </dialog>
  );
}

interface MissingTargetDialogProps {
  job: JobId;
  seq: number;
  question: MissingTargetQuestion;
}

/**
 * A target folder that isn't there, or whose path is longer than Windows takes (Part II):
 * Create makes it and the copy goes on; Shorten stops the job so the path can be
 * shortened, nothing moved.
 */
export function MissingTargetDialog({
  job,
  seq,
  question,
}: MissingTargetDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const createRef = useRef<HTMLButtonElement>(null);
  const { isAnswered, choose } = useAnswer(job, seq);
  useModalDialog(dialogRef, createRef);
  const words = missingTargetWords(question);
  const titleId = `job-target-${job}`;
  const shorten = () => {
    cancelJob(job);
    notify("Nothing was copied. Shorten the target's path, then copy again.");
  };
  return (
    <dialog
      ref={dialogRef}
      className="job-question"
      aria-labelledby={titleId}
      onKeyDown={(e) => e.stopPropagation()}
      onCancel={(e) => {
        e.preventDefault();
        cancelJob(job);
      }}
    >
      <h2 id={titleId} className="job-question-title">
        {words.title}
      </h2>
      <p className="job-question-message">{words.message}</p>
      <div className="job-question-buttons">
        <button
          ref={createRef}
          type="button"
          className="button"
          data-default
          disabled={isAnswered}
          onClick={() => choose("create")}
        >
          Create
        </button>
        <button
          type="button"
          className="button"
          disabled={isAnswered}
          onClick={shorten}
        >
          Shorten
        </button>
      </div>
    </dialog>
  );
}
