import { useEffect, useRef, useState } from "react";
import {
  type CompareBy,
  type Comparison_Serialize as Comparison,
  commands,
  type SyncDirection,
} from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import { formatDate } from "../../lib/format-date";
import { useNow } from "../../lib/use-now";
import { startJobWith } from "../ops/jobs";
import { type CompareStart, compareStartNow } from "./compare-actions";
import {
  actionText,
  countsText,
  leftAloneText,
  planText,
  replaceForGoodQuestion,
  shownRows,
  sideText,
  stateWord,
} from "./compare-model";
import "../ops/ops.css";
import "./compare.css";

type Shown =
  | { kind: "comparing" }
  | { kind: "compared"; comparison: Comparison }
  | { kind: "failed"; message: string };

/** How many rows, and preview lines, the dialog draws; the rest are counted. */
const ROWS_DRAWN = 500;

const CRITERIA: readonly { key: keyof CompareBy; label: string }[] = [
  { key: "size", label: "Size" },
  { key: "date", label: "Date" },
  { key: "contents", label: "Contents (reads the files)" },
];

const DIRECTIONS: readonly { value: SyncDirection; label: string }[] = [
  { value: "leftToRight", label: "Left to right" },
  { value: "rightToLeft", label: "Right to left" },
  { value: "both", label: "Both ways" },
];

/** The Compare dialog on the folders the command took, as they were when it opened. */
export function CompareOverlay({ onClose }: { onClose(): void }) {
  const [start] = useState(compareStartNow);
  return start === null ? null : (
    <CompareDialog start={start} onClose={onClose} />
  );
}

function nameOf(path: string): string {
  const trimmed = path.replace(/\\+$/, "");
  return trimmed.slice(trimmed.lastIndexOf("\\") + 1) || path;
}

/**
 * Compare and sync two panes (DESIGN B-15): how each name stands in the left and right
 * folders, by size, date and, when asked, contents; then every copy a sync in the chosen
 * direction makes, listed before any is made, applied as one job that one undo reverses.
 */
export function CompareDialog({
  start,
  onClose,
}: {
  start: CompareStart;
  onClose(): void;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const [by, setBy] = useState<CompareBy>({
    size: true,
    date: true,
    contents: false,
  });
  const [round, setRound] = useState(0);
  const [shown, setShown] = useState<Shown>({ kind: "comparing" });
  const [direction, setDirection] = useState<SyncDirection>("leftToRight");
  const [showSame, setShowSame] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  // Asking before older files go for good where a side has no recycle bin.
  const [isAskingForGood, setIsAskingForGood] = useState(false);
  const keepRef = useRef<HTMLButtonElement>(null);
  const now = useNow(60_000);
  useModalDialog(dialogRef, closeRef);

  // The safe answer has the focus when the question shows.
  useEffect(() => {
    if (isAskingForGood) keepRef.current?.focus();
  }, [isAskingForGood]);

  const { left, right } = start;
  useEffect(() => {
    void round;
    let isCurrent = true;
    setShown({ kind: "comparing" });
    setProblem(null);
    setIsAskingForGood(false);
    void commands.compareFolders({ left, right, by }).then((result) => {
      if (!isCurrent) return;
      setShown(
        result.status === "ok"
          ? { kind: "compared", comparison: result.data }
          : { kind: "failed", message: result.error.message },
      );
    });
    return () => {
      isCurrent = false;
    };
  }, [left, right, by, round]);

  const comparison = shown.kind === "compared" ? shown.comparison : null;
  const plan =
    comparison === null
      ? []
      : direction === "leftToRight"
        ? comparison.plans.leftToRight
        : direction === "rightToLeft"
          ? comparison.plans.rightToLeft
          : comparison.plans.both;
  const rows = comparison === null ? [] : shownRows(comparison.rows, showSame);
  const leftAlone =
    comparison === null ? null : leftAloneText(comparison.rows, direction);
  const forGood =
    comparison === null ? null : replaceForGoodQuestion(plan, comparison.noBin);

  const sync = async (replaceForGood: boolean) => {
    if (comparison === null) return;
    setProblem(null);
    setIsAskingForGood(false);
    const job = await startJobWith(
      "Sync",
      (channel) =>
        commands.compareSync(
          { comparison: comparison.id, direction, replaceForGood },
          channel,
        ),
      setProblem,
    );
    if (job !== null) onClose();
  };

  return (
    <dialog
      ref={dialogRef}
      className="job-question compare"
      aria-labelledby="compare-title"
      // The dialog is modal: the window's own keys wait for it.
      onKeyDown={(e) => e.stopPropagation()}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <h2 id="compare-title" className="job-question-title">
        {start.mode === "sync" ? "Sync" : "Compare"} “{nameOf(left)}” and “
        {nameOf(right)}”
      </h2>
      <p className="job-question-message compare-folders">
        Left: {left}
        <br />
        Right: {right}
      </p>
      <fieldset className="compare-choice">
        <legend>Compare by name and</legend>
        {CRITERIA.map(({ key, label }) => (
          <label key={key}>
            <input
              type="checkbox"
              checked={by[key]}
              onChange={(e) => setBy({ ...by, [key]: e.target.checked })}
            />
            {label}
          </label>
        ))}
      </fieldset>
      <div role="status">
        {shown.kind === "comparing" && (
          <p className="job-question-message">Comparing…</p>
        )}
        {shown.kind === "failed" && (
          <p className="job-question-message">{shown.message}</p>
        )}
        {comparison !== null && (
          <p className="job-question-message">
            {countsText(comparison.rows)}
            {comparison.lastSyncMs !== null &&
              `. Last synced ${formatDate(comparison.lastSyncMs, now, "relative")}`}
          </p>
        )}
      </div>
      {comparison !== null && comparison.rows.length > 0 && (
        <>
          <label className="compare-same">
            <input
              type="checkbox"
              checked={showSame}
              onChange={(e) => setShowSame(e.target.checked)}
            />
            Show identical items
          </label>
          <div className="compare-rows">
            <table>
              <caption className="compare-hidden">
                How each item stands in the two folders
              </caption>
              <thead>
                <tr>
                  <th scope="col">Item</th>
                  <th scope="col">Left</th>
                  <th scope="col">How it stands</th>
                  <th scope="col">Right</th>
                </tr>
              </thead>
              <tbody>
                {rows.slice(0, ROWS_DRAWN).map((row) => (
                  <tr key={row.path} data-state={row.state}>
                    <td className="compare-path">
                      {row.path}
                      {row.itemsInside > 0 &&
                        ` (${row.itemsInside.toLocaleString()} inside)`}
                    </td>
                    <td>{sideText(row.left, now)}</td>
                    <td className="compare-state">{stateWord(row.state)}</td>
                    <td>{sideText(row.right, now)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          {rows.length > ROWS_DRAWN && (
            <p className="job-question-message compare-more">
              …and {(rows.length - ROWS_DRAWN).toLocaleString()} more
            </p>
          )}
          <fieldset className="compare-choice">
            <legend>Sync</legend>
            {DIRECTIONS.map(({ value, label }) => (
              <label key={value}>
                <input
                  type="radio"
                  name="compare-direction"
                  checked={direction === value}
                  onChange={() => {
                    setDirection(value);
                    setIsAskingForGood(false);
                  }}
                />
                {label}
              </label>
            ))}
          </fieldset>
          <p className="job-question-message">
            {planText(plan, direction, comparison.noBin)}
          </p>
          {leftAlone !== null && (
            <p className="job-question-message compare-left-alone">
              {leftAlone}
            </p>
          )}
          {plan.length > 0 && (
            <ol className="compare-plan" aria-label="What the sync copies">
              {plan.slice(0, ROWS_DRAWN).map((action) => (
                <li key={`${action.toRight}:${action.path}`}>
                  {actionText(action)}
                </li>
              ))}
            </ol>
          )}
        </>
      )}
      {problem !== null && (
        <p className="job-question-message" role="alert">
          {problem}
        </p>
      )}
      {isAskingForGood && forGood !== null && (
        <fieldset
          className="compare-for-good"
          aria-labelledby="compare-for-good-question"
        >
          <p id="compare-for-good-question" className="job-question-message">
            {forGood.message}
          </p>
          <p className="job-question-message">{forGood.detail}</p>
          <div className="job-question-buttons">
            <button
              type="button"
              className="button"
              onClick={() => void sync(true)}
            >
              {forGood.confirm}
            </button>
            <button
              ref={keepRef}
              type="button"
              className="button"
              onClick={() => setIsAskingForGood(false)}
            >
              Cancel
            </button>
          </div>
        </fieldset>
      )}
      <div className="job-question-buttons">
        <button
          type="button"
          className="button"
          disabled={shown.kind === "comparing"}
          onClick={() => setRound((r) => r + 1)}
        >
          Compare again
        </button>
        <button
          type="button"
          className="button"
          disabled={plan.length === 0}
          onClick={() => {
            if (forGood !== null) setIsAskingForGood(true);
            else void sync(false);
          }}
        >
          Sync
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
