import { useEffect, useId, useRef, useState } from "react";
import type { Answer, JobId } from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import { answerJob, cancelJob } from "./jobs";
import { mayAnswer, type NamesQuestion, nameMapWords } from "./ops-model";
import "./ops.css";

/** The two ways a name Windows can't take is made into one it does (B-20). */
type NameStyle = Extract<Answer, "lookAlike" | "underscores">;

const STYLES: readonly { value: NameStyle; label: string }[] = [
  {
    value: "lookAlike",
    label: "Look-alike characters, so names read the same",
  },
  { value: "underscores", label: "Underscores" },
];

/** The monotonic clock, read in effects and handlers only, never while rendering. */
function clockMs(): number {
  return performance.now();
}

interface NameMapDialogProps {
  job: JobId;
  /** The progress that carried the question: the answer names it. */
  seq: number;
  question: NamesQuestion;
}

/**
 * Names Windows can't take, found before a copy or a move begins (B-20): every rename,
 * in the style picked, shown before anything moves. Enter goes ahead under those names,
 * Skip leaves those items where they are, and Esc cancels the job.
 */
export function NameMapDialog({ job, seq, question }: NameMapDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const goRef = useRef<HTMLButtonElement>(null);
  const [style, setStyle] = useState<NameStyle>("lookAlike");
  const [isAnswered, setIsAnswered] = useState(false);
  const styleGroup = useId();

  useModalDialog(dialogRef, goRef);

  // When it showed; a press from before then (or a moment after) answers nothing.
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

  const words = nameMapWords(question);
  const titleId = `name-map-${job}`;
  return (
    <dialog
      ref={dialogRef}
      className="job-question name-map"
      aria-labelledby={titleId}
      aria-describedby={`${titleId}-intro`}
      // The dialog is modal: the window's own keys and quick filter wait for it.
      onKeyDown={(e) => e.stopPropagation()}
      onCancel={(e) => {
        e.preventDefault();
        cancelJob(job);
      }}
    >
      <h2 id={titleId} className="job-question-title">
        {words.title}
      </h2>
      <p id={`${titleId}-intro`} className="job-question-message">
        {words.intro}
      </p>
      {words.hasStyles && (
        <fieldset className="name-map-styles">
          <legend>In place of what Windows forbids</legend>
          {STYLES.map(({ value, label }) => (
            <label key={value}>
              <input
                type="radio"
                name={styleGroup}
                value={value}
                checked={style === value}
                onChange={() => setStyle(value)}
              />
              {label}
            </label>
          ))}
        </fieldset>
      )}
      <ul className="name-map-list" aria-label="Renames">
        {question.renames.map((row, at) => (
          // Two chosen items from different folders can share a name.
          // biome-ignore lint/suspicious/noArrayIndexKey: the list never changes while shown
          <li key={at} className="name-map-row">
            <span className="name-map-old">{row.item}</span>
            <span className="name-map-arrow" aria-hidden="true">
              →
            </span>
            <span className="name-map-new">
              <span className="name-map-hidden">becomes </span>
              {style === "lookAlike" ? row.lookAlike : row.underscores}
            </span>
            <span className="name-map-why">{row.why}</span>
          </li>
        ))}
      </ul>
      {words.more !== null && <p className="name-map-more">{words.more}</p>}
      <div className="job-question-buttons">
        <button
          ref={goRef}
          type="button"
          className="button"
          data-default
          disabled={isAnswered}
          onClick={() => choose(style)}
        >
          {words.go}
        </button>
        <button
          type="button"
          className="button"
          disabled={isAnswered}
          onClick={() => choose("skip")}
        >
          {words.skip}
        </button>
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
