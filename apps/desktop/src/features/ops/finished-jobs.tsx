import { useEffect, useRef, useState } from "react";
import {
  commands,
  type FinishedJob_Serialize as FinishedJob,
} from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import { formatDate } from "../../lib/format-date";
import { useNow } from "../../lib/use-now";
import { finishedRow } from "./ops-model";
import "./ops.css";

/**
 * Finished jobs… (DESIGN Part II `ops.finished`): the jobs journal.db remembers, newest
 * first: what was done to the first item, how it went, and when.
 */
export function FinishedJobsDialog({ onClose }: { onClose(): void }) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const [rows, setRows] = useState<FinishedJob[] | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const now = useNow(60_000);
  useModalDialog(dialogRef, closeRef);

  useEffect(() => {
    let isCurrent = true;
    void commands.jobsFinished().then((result) => {
      if (!isCurrent) return;
      if (result.status === "ok") setRows(result.data);
      else setProblem(result.error.message);
    });
    return () => {
      isCurrent = false;
    };
  }, []);

  return (
    <dialog
      ref={dialogRef}
      className="job-question finished-jobs"
      aria-labelledby="finished-title"
      // The dialog is modal: the window's own keys wait for it.
      onKeyDown={(e) => e.stopPropagation()}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <h2 id="finished-title" className="job-question-title">
        Finished jobs
      </h2>
      {problem !== null && <p className="job-question-message">{problem}</p>}
      {rows === null && problem === null && (
        <p className="job-question-message">Loading…</p>
      )}
      {rows?.length === 0 && (
        <p className="job-question-message">No finished jobs yet.</p>
      )}
      {rows !== null && rows.length > 0 && (
        <ol className="finished-list">
          {rows.map((job) => {
            const row = finishedRow(job);
            return (
              <li key={job.id}>
                <span className="finished-what">{row.what}</span>
                <span className="finished-how">{row.how}</span>
                <span className="finished-when">
                  {formatDate(job.finishedMs, now, "relative")}
                </span>
              </li>
            );
          })}
        </ol>
      )}
      <div className="job-question-buttons">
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
