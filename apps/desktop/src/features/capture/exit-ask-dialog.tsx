import { type RefObject, useEffect, useRef, useState } from "react";
import { commands } from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import "../ops/ops.css";

interface ExitAskFaceProps {
  /** Why Files did not exit: the second face; null for the question. */
  failure: string | null;
  isStopping: boolean;
  /** The face's first button, where focus goes. */
  firstRef: RefObject<HTMLButtonElement | null>;
  onStop(): void;
  onCancel(): void;
}

/**
 * exit.ask's two faces: the question, saying "Stopping the recording…" politely while it
 * stops; and "Files did not exit" with why, said at once.
 */
export function ExitAskFace({
  failure,
  isStopping,
  firstRef,
  onStop,
  onCancel,
}: ExitAskFaceProps) {
  if (failure === null) {
    return (
      <>
        <h2 id="exit-ask-title" className="job-question-title">
          A recording is running. Stop it and exit?
        </h2>
        <p id="exit-ask-detail" className="job-question-message" role="status">
          {isStopping ? "Stopping the recording…" : ""}
        </p>
        <div className="job-question-buttons">
          <button
            ref={firstRef}
            type="button"
            className="button"
            data-default
            disabled={isStopping}
            onClick={onStop}
          >
            Stop it and exit
          </button>
          <button
            type="button"
            className="button"
            aria-keyshortcuts="Escape"
            onClick={onCancel}
          >
            Cancel
          </button>
        </div>
      </>
    );
  }
  return (
    <>
      <h2 id="exit-ask-title" className="job-question-title">
        Files did not exit
      </h2>
      <p id="exit-ask-detail" className="job-question-message" role="alert">
        {failure}
      </p>
      <div className="job-question-buttons">
        <button
          ref={firstRef}
          type="button"
          className="button"
          data-default
          onClick={onCancel}
        >
          OK
        </button>
      </div>
    </>
  );
}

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

  // The failure face's OK takes the place of the button that had focus: focus it.
  useEffect(() => {
    if (failure !== null) firstRef.current?.focus();
  }, [failure]);

  const stopAndExit = async () => {
    setIsStopping(true);
    const result = await commands.appStopRecordingAndExit();
    setIsStopping(false);
    if (result.status === "error") setFailure(result.error.message);
    else onClose();
  };

  // Cancel or Esc while it stops: the recording is still finished and kept, and Files
  // stays open instead of exiting once it has.
  const cancel = () => {
    if (isStopping) void commands.appCancelExit();
    onClose();
  };

  return (
    <dialog
      ref={dialogRef}
      className="job-question"
      aria-labelledby="exit-ask-title"
      aria-describedby="exit-ask-detail"
      // The dialog is modal: the window's own keys wait for it.
      data-keeps-keys
      onKeyDown={(e) => e.stopPropagation()}
      onCancel={(e) => {
        e.preventDefault();
        cancel();
      }}
    >
      <ExitAskFace
        failure={failure}
        isStopping={isStopping}
        firstRef={firstRef}
        onStop={() => void stopAndExit()}
        onCancel={cancel}
      />
    </dialog>
  );
}
