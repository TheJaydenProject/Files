import { useEffect, useRef, useState } from "react";
import { commands, type DuplicateSet, type JobId } from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import { formatSize } from "../../lib/format-size";
import { cancelJob, startJobWith, useJobs } from "../ops/jobs";
import { foundText, setTitle, shownPath } from "./duplicates-model";
import "../ops/ops.css";
import "./duplicates.css";

type Shown =
  | { kind: "starting" }
  | { kind: "looking"; job: JobId }
  | {
      kind: "found";
      sets: DuplicateSet[];
      cloudOnly: number;
      cloudFolders: number;
    }
  | { kind: "failed"; message: string };

/**
 * Find duplicates… (DESIGN B-16): looks under `folder`, its subfolders included, for
 * files with the same content, as a job with its card; then lists each set, biggest
 * first. A path goes to that file in the pane. Closing while it looks stops it.
 */
export function DuplicatesDialog({
  folder,
  onShow,
  onClose,
}: {
  folder: string;
  onShow(path: string): void;
  onClose(): void;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const [shown, setShown] = useState<Shown>({ kind: "starting" });
  const asked = useRef(false);
  const jobs = useJobs();
  useModalDialog(dialogRef, closeRef);

  useEffect(() => {
    let isCurrent = true;
    void startJobWith(
      "Find duplicates",
      (channel) => commands.duplicatesFind({ folder }, channel),
      (message) => {
        if (isCurrent) setShown({ kind: "failed", message });
      },
    ).then((job) => {
      if (job === null) return;
      if (isCurrent) setShown({ kind: "looking", job });
      // The dialog closed before the job started: nobody wants its answer.
      else cancelJob(job);
    });
    return () => {
      isCurrent = false;
    };
  }, [folder]);

  const progress = shown.kind === "looking" ? jobs.get(shown.job) : undefined;
  useEffect(() => {
    if (shown.kind !== "looking" || progress === undefined) return;
    if (progress.state === "done" && !asked.current) {
      asked.current = true;
      void commands.duplicatesFound({ job: shown.job }).then((found) =>
        setShown({
          kind: "found",
          sets: found?.sets ?? [],
          cloudOnly: found?.cloudOnly ?? 0,
          cloudFolders: found?.cloudFolders ?? 0,
        }),
      );
    } else if (progress.state === "failed") {
      setShown({ kind: "failed", message: progress.error?.message ?? "" });
    } else if (progress.state === "cancelled") {
      setShown({ kind: "failed", message: "Stopped before it finished." });
    }
  }, [shown, progress]);

  const close = () => {
    if (shown.kind === "looking") cancelJob(shown.job);
    onClose();
  };
  return (
    <dialog
      ref={dialogRef}
      className="job-question duplicates"
      aria-labelledby="duplicates-title"
      // The dialog is modal: the window's own keys wait for it.
      onKeyDown={(e) => e.stopPropagation()}
      onCancel={(e) => {
        e.preventDefault();
        close();
      }}
    >
      <h2 id="duplicates-title" className="job-question-title">
        Find duplicates
      </h2>
      <p className="job-question-message duplicates-folder">{folder}</p>
      <div role="status">
        {(shown.kind === "starting" || shown.kind === "looking") && (
          <p className="job-question-message">
            {progress === undefined || progress.itemsDone === 0
              ? "Looking for files of the same size…"
              : `Comparing: ${progress.itemsDone.toLocaleString()} files read, ${formatSize(progress.bytesDone, 1024)}`}
          </p>
        )}
        {shown.kind === "failed" && (
          <p className="job-question-message">{shown.message}</p>
        )}
        {shown.kind === "found" && (
          <p className="job-question-message">
            {foundText(shown.sets, shown.cloudOnly, shown.cloudFolders)}
          </p>
        )}
      </div>
      {shown.kind === "found" && shown.sets.length > 0 && (
        <ul className="duplicates-sets">
          {shown.sets.map((set) => (
            <li key={set.paths[0]} className="duplicates-set">
              <h3 className="duplicates-set-title">{setTitle(set)}</h3>
              <ul className="duplicates-paths">
                {set.paths.map((path) => (
                  <li key={path}>
                    <button
                      type="button"
                      className="duplicates-path"
                      title={`Go to ${path}`}
                      onClick={() => onShow(path)}
                    >
                      {shownPath(path, folder)}
                    </button>
                  </li>
                ))}
              </ul>
            </li>
          ))}
        </ul>
      )}
      <div className="job-question-buttons">
        {shown.kind === "looking" && (
          <button
            type="button"
            className="button"
            onClick={() => cancelJob(shown.job)}
          >
            Stop
          </button>
        )}
        <button
          ref={closeRef}
          type="button"
          className="button"
          data-default
          aria-keyshortcuts="Escape"
          onClick={close}
        >
          Close
        </button>
      </div>
    </dialog>
  );
}
