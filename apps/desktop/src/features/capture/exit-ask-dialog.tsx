import { useRef, useState } from "react";
import { commands } from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import "../ops/ops.css";

interface ExitAskDialogProps {
  onClose(): void;
}

/**
 * Exiting during a recording (DESIGN Part II `exit.ask`): "A recording is running. Stop
 * it and exit?" with "Stop it and exit" (it is finished and kept first) and Cancel; when
 * the exit fails, the second face: "Files did not exit", why, and OK.
 */
export function ExitAskDialog({ onClose }: ExitAskDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const firstRef = useRef<HTMLButtonElement>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [isStopping, setIsStopping] = useState(false);
  useModalDialog(dialogRef, firstRef);

  const stopAndExit = async () => {
    setIsStopping(true);
    const result = await commands.appStopRecordingAndExit();
    setIsStopping(false);
    if (result.status === "error") setFailure(result.error.message);
    else onClose();
  };

  return (
    <dialog
      ref={dialogRef}
      className="job-question"
      aria-labelledby="exit-ask-title"
      aria-describedby="exit-ask-detail"
      // The dialog is modal: the window's own keys wait for it.
      onKeyDown={(e) => e.stopPropagation()}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      {failure === null ? (
        <>
          <h2 id="exit-ask-title" className="job-question-title">
            A recording is running. Stop it and exit?
          </h2>
          <p id="exit-ask-detail" className="job-question-message">
            {isStopping ? "Stopping the recording…" : ""}
          </p>
          <div className="job-question-buttons">
            <button
              ref={firstRef}
              type="button"
              className="button"
              data-default
              disabled={isStopping}
              onClick={() => void stopAndExit()}
            >
              Stop it and exit
            </button>
            <button
              type="button"
              className="button"
              aria-keyshortcuts="Escape"
              onClick={onClose}
            >
              Cancel
            </button>
          </div>
        </>
      ) : (
        <>
          <h2 id="exit-ask-title" className="job-question-title">
            Files did not exit
          </h2>
          <p id="exit-ask-detail" className="job-question-message">
            {failure}
          </p>
          <div className="job-question-buttons">
            <button
              ref={firstRef}
              type="button"
              className="button"
              data-default
              onClick={onClose}
            >
              OK
            </button>
          </div>
        </>
      )}
    </dialog>
  );
}
