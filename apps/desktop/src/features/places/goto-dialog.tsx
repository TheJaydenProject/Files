import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import { commands } from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import "../palette/palette.css";
import { matchFolderName, paletteMode } from "./places-model";

interface GoToDialogProps {
  /** The source pane's folder, whose subfolders a bare name is matched against. */
  folder: string;
  /** The pane's title, for the placeholder. */
  title: string;
  onGo(place: string): void;
  onClose(): void;
}

function join(folder: string, name: string): string {
  return folder.endsWith("\\") ? `${folder}${name}` : `${folder}\\${name}`;
}

/**
 * Go to folder (DESIGN `goto.dialog`): a path goes there; a bare name is matched
 * against the folders in the current pane, a name that starts with it first.
 */
export function GoToDialog({ folder, title, onGo, onClose }: GoToDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const [text, setText] = useState("");
  const [names, setNames] = useState<readonly string[]>([]);

  useModalDialog(dialogRef, inputRef);

  useEffect(() => {
    void commands.treeChildren({ path: folder }).then((result) => {
      if (result.status === "ok") setNames(result.data);
    });
  }, [folder]);

  const typed = text.trim();
  const isPath = paletteMode(typed) === "path";
  const match = isPath ? undefined : matchFolderName(typed, names);
  const target = match === undefined ? typed : join(folder, match);

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
    e.preventDefault();
    if (typed !== "") onGo(target);
  };

  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: the click is on the backdrop; keyboard users close with Esc through the dialog's cancel event.
    <dialog
      ref={dialogRef}
      className="palette"
      aria-labelledby="goto-label"
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onClick={(e) => {
        if (e.target === dialogRef.current) onClose();
      }}
    >
      <input
        ref={inputRef}
        className="palette-input"
        aria-labelledby="goto-label"
        aria-describedby="goto-where"
        placeholder={`Path, or name in ${title}`}
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={onKeyDown}
        spellCheck={false}
        autoComplete="off"
      />
      <p id="goto-where" className="palette-empty" role="status">
        {typed === ""
          ? ""
          : isPath || match !== undefined
            ? `Enter goes to ${target}`
            : "No match. Enter goes there as typed."}
      </p>
      <p className="palette-footer">
        <span id="goto-label">Go to folder</span>
        <span>Enter goes, Esc closes</span>
      </p>
    </dialog>
  );
}
