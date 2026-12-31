import { type KeyboardEvent, useRef, useState } from "react";
import { useModalDialog } from "../../components/use-modal-dialog";
import "../palette/palette.css";
import "../capture/capture.css";
import "./frame.css";
import type { WorkspaceAsk } from "./workspace-actions";
import {
  deleteWorkspaceNamed,
  openWorkspaceNamed,
  replacesWorkspace,
  saveWorkspaceAs,
  type WorkspaceDeps,
} from "./workspaces";

interface WorkspaceDialogProps {
  ask: WorkspaceAsk;
  deps: WorkspaceDeps;
  onClose(): void;
}

const TITLES = {
  save: "Save workspace",
  open: "Open workspace",
  delete: "Delete workspace",
} as const;

/**
 * Save, Open or Delete workspace… (B-38): a name for the window tab shown, or one of the
 * workspaces kept. Saving under a name that's taken replaces that workspace, and the
 * button says so.
 */
/** What's said of entries state.toml holds that didn't read (13A fix X28). */
function unreadNote(unread: number): string | null {
  if (unread <= 0) return null;
  return unread === 1
    ? "1 saved workspace in state.toml couldn't be read. Files keeps it there as it is."
    : `${unread} saved workspaces in state.toml couldn't be read. Files keeps them there as they are.`;
}

export function WorkspaceDialog({ ask, deps, onClose }: WorkspaceDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  // Save starts in its name box. Open and Delete start on the list, or on Cancel when
  // none is kept: never on a name, which acts at once, so a held Enter from the palette
  // does nothing (X29).
  const firstRef = useRef<
    HTMLInputElement & HTMLButtonElement & HTMLUListElement
  >(null);
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  useModalDialog(dialogRef, firstRef);
  const isSave = ask.mode === "save";
  const replaces = isSave ? replacesWorkspace(name, ask.names) : null;
  const note = unreadNote(ask.unread);

  const save = async () => {
    const problem = await saveWorkspaceAs(name, deps);
    if (problem === null) onClose();
    else setError(problem);
  };

  const choose = async (chosen: string) => {
    if (ask.mode === "open") await openWorkspaceNamed(chosen, deps);
    else await deleteWorkspaceNamed(chosen, deps);
    onClose();
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDialogElement>) => {
    // The dialog is modal: the window's own keys wait for it.
    e.stopPropagation();
    if (!isSave || e.key !== "Enter" || e.nativeEvent.isComposing) return;
    if (e.target instanceof HTMLButtonElement) return;
    e.preventDefault();
    void save();
  };

  return (
    <dialog
      ref={dialogRef}
      className="palette"
      aria-labelledby="workspace-title"
      aria-describedby="workspace-problem"
      onKeyDown={onKeyDown}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <h2 id="workspace-title" className="capture-header">
        {TITLES[ask.mode]}
      </h2>
      {isSave && (
        <div className="capture-fields capture-fields-stacked">
          <label className="capture-field capture-field-wide">
            Name for the window tab shown
            <input
              ref={firstRef}
              value={name}
              spellCheck={false}
              autoComplete="off"
              onChange={(e) => {
                setName(e.target.value);
                setError(null);
              }}
            />
          </label>
        </div>
      )}
      {note !== null && <p className="palette-empty">{note}</p>}
      {ask.names.length === 0 && !isSave ? (
        note === null && (
          <p className="palette-empty">
            No workspaces are kept yet. Save workspace… keeps the window tab
            shown.
          </p>
        )
      ) : (
        <ul
          ref={isSave ? undefined : firstRef}
          tabIndex={isSave ? undefined : -1}
          className="workspace-names"
          aria-label="Workspaces kept"
        >
          {ask.names.map((kept) => (
            <li key={kept}>
              <button
                type="button"
                className="button"
                aria-label={
                  ask.mode === "delete" ? `Delete ${kept}` : undefined
                }
                onClick={() => {
                  if (isSave) setName(kept);
                  else void choose(kept);
                }}
              >
                {kept}
              </button>
            </li>
          ))}
        </ul>
      )}
      <p id="workspace-problem" className="palette-empty" role="alert">
        {error ??
          (replaces === null
            ? ""
            : `Saving replaces the workspace “${replaces}”.`)}
      </p>
      <div className="capture-buttons">
        {isSave && (
          <button
            type="button"
            className="button"
            data-default
            onClick={() => void save()}
          >
            {replaces === null ? "Save" : "Replace"}
          </button>
        )}
        <button
          ref={!isSave && ask.names.length === 0 ? firstRef : undefined}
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
