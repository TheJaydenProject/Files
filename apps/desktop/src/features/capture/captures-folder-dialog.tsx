import { type KeyboardEvent, useRef, useState } from "react";
import { useModalDialog } from "../../components/use-modal-dialog";
import "../palette/palette.css";
import "./capture.css";
import { chooseFolder, type FolderAsk } from "./capture-actions";
import { capturesFolderChoice } from "./trim-model";

interface CapturesFolderDialogProps {
  ask: FolderAsk;
  /** Keeps `folder` as `captures.folder` ("" for Files' own); the refusal's words. */
  save(folder: string): Promise<string | null>;
  onClose(): void;
}

/**
 * Captures folder… (DESIGN Part II `captures.folder`): where snips and recordings go,
 * typed or chosen, with "Files' own: <path>" (Captures in your Pictures folder) to go
 * back to the default; empty is Files' own too. A typed folder must be a full path;
 * the quotes of Copy as path are taken off.
 */
export function CapturesFolderDialog({
  ask,
  save,
  onClose,
}: CapturesFolderDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const [folder, setFolder] = useState(ask.current);
  const [error, setError] = useState<string | null>(null);
  useModalDialog(dialogRef, inputRef);

  const keep = async () => {
    const choice = capturesFolderChoice(folder, ask.own);
    if ("problem" in choice) {
      setError(choice.problem);
      return;
    }
    const refusal = await save(choice.folder);
    if (refusal === null) onClose();
    else setError(refusal);
  };

  const choose = async () => {
    const chosen = await chooseFolder(
      "Choose where captures go",
      folder.trim() === "" ? ask.own : folder,
    );
    if (chosen !== null) {
      setFolder(chosen);
      setError(null);
    }
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDialogElement>) => {
    // The dialog is modal: the window's own keys wait for it.
    e.stopPropagation();
    if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
    if (e.target instanceof HTMLButtonElement) return;
    e.preventDefault();
    void keep();
  };

  return (
    <dialog
      ref={dialogRef}
      className="palette"
      aria-labelledby="captures-folder-title"
      aria-describedby="captures-folder-problem"
      onKeyDown={onKeyDown}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <h2 id="captures-folder-title" className="capture-header">
        Captures folder
      </h2>
      <div className="capture-fields capture-fields-stacked">
        <label className="capture-field capture-field-wide">
          Where snips and recordings go
          <input
            ref={inputRef}
            value={folder}
            placeholder={ask.own}
            spellCheck={false}
            autoComplete="off"
            onChange={(e) => {
              setFolder(e.target.value);
              setError(null);
            }}
          />
        </label>
      </div>
      <p id="captures-folder-problem" className="palette-empty" role="alert">
        {error ?? ""}
      </p>
      <div className="capture-buttons">
        <button
          type="button"
          className="button"
          onClick={() => {
            setFolder("");
            setError(null);
          }}
        >
          Files' own: {ask.own}
        </button>
        <button type="button" className="button" onClick={() => void choose()}>
          Choose…
        </button>
        <button
          type="button"
          className="button"
          data-default
          onClick={() => void keep()}
        >
          Save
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
    </dialog>
  );
}
