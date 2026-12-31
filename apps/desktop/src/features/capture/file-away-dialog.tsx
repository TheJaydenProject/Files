import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import { events } from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import "../palette/palette.css";
import "./capture.css";
import { chooseFolder, type FileAwayAsk, fileAwayNow } from "./capture-actions";
import { fileAwayTitle } from "./trim-model";

interface FileAwayDialogProps {
  ask: FileAwayAsk;
  onClose(): void;
}

/**
 * Rename and file away… (DESIGN Part II `captures.fileAway`): "File away N captures",
 * "Give a name." and "Choose the folder to file them in." ("Type, drop or choose a
 * folder"). The captures are renamed for the name (numbered, oldest first, for several)
 * and moved there, as one undo step. A refusal stays, with the reason below.
 */
export function FileAwayDialog({ ask, onClose }: FileAwayDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const nameRef = useRef<HTMLInputElement>(null);
  const [name, setName] = useState("");
  const [folder, setFolder] = useState(ask.folder);
  const [error, setError] = useState<string | null>(null);
  useModalDialog(dialogRef, nameRef);

  // A folder dropped on the folder box goes in it (the pane under the dialog takes no
  // drop while it is open); a drop on another window isn't this dialog's.
  useEffect(() => {
    const here = getCurrentWebviewWindow();
    const stop = events.dragOverWindow(here).listen(({ payload }) => {
      if (payload.kind !== "dropped" || payload.paths[0] === undefined) return;
      const ratio = window.devicePixelRatio;
      const under = document.elementFromPoint(
        payload.x / ratio,
        payload.y / ratio,
      );
      if (under?.closest(".capture-folder-box") === null) return;
      setFolder(payload.paths[0]);
      setError(null);
    });
    return () => void stop.then((unlisten) => unlisten());
  }, []);

  const fileThem = async () => {
    const refusal = await fileAwayNow(ask, name, folder);
    if (refusal === null) onClose();
    else setError(refusal);
  };

  const choose = async () => {
    const chosen = await chooseFolder(
      "Choose the folder to file them in",
      folder,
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
    void fileThem();
  };

  return (
    <dialog
      ref={dialogRef}
      className="palette"
      aria-labelledby="file-away-title"
      aria-describedby="file-away-problem"
      onKeyDown={onKeyDown}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <h2 id="file-away-title" className="capture-header">
        {fileAwayTitle(ask.count)}
      </h2>
      <div className="capture-fields capture-fields-stacked">
        <label className="capture-field capture-field-wide">
          Give a name.
          <input
            ref={nameRef}
            value={name}
            spellCheck={false}
            autoComplete="off"
            onChange={(e) => {
              setName(e.target.value);
              setError(null);
            }}
          />
        </label>
        <label className="capture-field capture-field-wide capture-folder-box">
          Choose the folder to file them in.
          <input
            value={folder}
            placeholder="Type, drop or choose a folder"
            spellCheck={false}
            autoComplete="off"
            onChange={(e) => {
              setFolder(e.target.value);
              setError(null);
            }}
          />
        </label>
      </div>
      <p id="file-away-problem" className="palette-empty" role="alert">
        {error ?? ""}
      </p>
      <div className="capture-buttons">
        <button type="button" className="button" onClick={() => void choose()}>
          Choose…
        </button>
        <button
          type="button"
          className="button"
          data-default
          onClick={() => void fileThem()}
        >
          File away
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
