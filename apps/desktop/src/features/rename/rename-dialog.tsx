import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import {
  commands,
  type RenamePreview_Serialize as RenamePreview,
  type RenameSource,
  type Rule_Serialize as Rule,
} from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import "../palette/palette.css";
import "./rename-dialog.css";
import {
  addRule,
  countsLine,
  firstRows,
  outcomeText,
  removeRule,
  renamedCount,
  rulesOf,
  setFind,
  setPattern,
  startOnce,
} from "./rename-model";

/** How many items the preview names; the rest are counted. */
const SHOWN = 200;

interface RenameDialogProps {
  /** What is renamed, in the pane's order. */
  sources: readonly RenameSource[];
  /** Runs the batch; resolves with why it was refused, or null once it runs. */
  onRun(rules: Rule[]): Promise<string | null>;
  onClose(): void;
}

/**
 * Rename by rules (`Ctrl+M`, DESIGN Part II `rename.dialog`): each rule's find and new
 * name, and a live preview of every item with the counts "N unchanged" and "N skipped".
 * Enter renames; a rule that can't run says which and why.
 */
export function RenameDialog({ sources, onRun, onClose }: RenameDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const firstRef = useRef<HTMLInputElement>(null);
  const [rows, setRows] = useState(firstRows);
  const [preview, setPreview] = useState<RenamePreview | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [starter] = useState(startOnce);

  useModalDialog(dialogRef, firstRef);

  // The preview follows every edit; an answer to an older edit is dropped.
  const rulesKey = JSON.stringify(rulesOf(rows));
  useEffect(() => {
    let isCurrent = true;
    const rules = JSON.parse(rulesKey) as Rule[];
    void commands
      .renamePreview({ sources: [...sources], rules })
      .then((result) => {
        if (!isCurrent) return;
        if (result.status === "error") {
          setPreview(null);
          setProblem(result.error.message);
        } else {
          setPreview(result.data);
          setProblem(null);
        }
      });
    return () => {
      isCurrent = false;
    };
  }, [rulesKey, sources]);

  const renamed = preview === null ? 0 : renamedCount(preview.plan);

  const run = async () => {
    if (renamed === 0 || !starter.begin()) return;
    const refusal = await onRun(rulesOf(rows));
    if (refusal === null) onClose();
    else {
      starter.refused();
      setProblem(refusal);
    }
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
    e.preventDefault();
    void run();
  };

  const what =
    sources.length === 1
      ? `“${sources[0]?.name ?? ""}”`
      : `${sources.length} items`;

  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: the click is on the backdrop; keyboard users close with Esc through the dialog's cancel event.
    <dialog
      ref={dialogRef}
      className="palette rename-dialog"
      aria-labelledby="rename-title"
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onClick={(e) => {
        if (e.target === dialogRef.current) onClose();
      }}
    >
      <h2 id="rename-title" className="rename-title">
        Rename {what} by rules
      </h2>
      <ol className="rename-rules">
        {rows.map((row, at) => (
          <li key={row.id} className="rename-rule">
            <span className="rename-rule-number">Rule {at + 1}</span>
            <label className="rename-field">
              <span>Find</span>
              <input
                ref={at === 0 ? firstRef : undefined}
                className="palette-input rename-input"
                value={row.find ?? ""}
                placeholder="Every name (or a regular expression)"
                onChange={(e) => setRows(setFind(rows, row.id, e.target.value))}
                onKeyDown={onKeyDown}
                spellCheck={false}
                autoComplete="off"
              />
            </label>
            <label className="rename-field">
              <span>New name</span>
              <input
                className="palette-input rename-input"
                value={row.pattern}
                onChange={(e) =>
                  setRows(setPattern(rows, row.id, e.target.value))
                }
                onKeyDown={onKeyDown}
                spellCheck={false}
                autoComplete="off"
              />
            </label>
            <button
              type="button"
              className="rename-button"
              aria-label={`Remove rule ${at + 1}`}
              onClick={() => setRows(removeRule(rows, row.id))}
            >
              Remove
            </button>
          </li>
        ))}
      </ol>
      <div className="rename-row">
        <button
          type="button"
          className="rename-button"
          onClick={() => setRows(addRule(rows))}
        >
          Add a rule
        </button>
        <p className="rename-help">
          Find reads each name without its extension. {"{1}"} to {"{9}"} take
          the find's parts; {"{name}"}, {"{ext}"}, {"{n}"} or {"{n:3}"} for
          numbers, {"{a}"} for letters; %Y %y %m %d %H %M %S from the modified
          date.
        </p>
      </div>
      <p className="rename-problem" role="alert">
        {problem ?? ""}
      </p>
      {preview !== null && (
        <p className="rename-counts" role="status">
          {countsLine(preview.plan)}
        </p>
      )}
      {preview?.clashProblem && (
        <p className="rename-counts">{preview.clashProblem}</p>
      )}
      {preview !== null && (
        <ul className="rename-preview" aria-label="Preview">
          {preview.plan.outcomes.slice(0, SHOWN).map((outcome, at) => {
            const source = sources[at];
            const { text, isSkipped } = outcomeText(outcome);
            return (
              <li key={source?.path ?? at} className="rename-preview-row">
                <span className="rename-from">{source?.name}</span>
                <span aria-hidden="true">→</span>
                <span className={isSkipped ? "rename-skipped" : "rename-to"}>
                  {text}
                </span>
              </li>
            );
          })}
          {preview.plan.outcomes.length > SHOWN && (
            <li className="rename-preview-row rename-more">
              and {preview.plan.outcomes.length - SHOWN} more
            </li>
          )}
        </ul>
      )}
      <div className="rename-actions">
        <button
          type="button"
          className="rename-button rename-primary"
          disabled={renamed === 0}
          onClick={() => void run()}
        >
          {renamed === 1 ? "Rename 1 item" : `Rename ${renamed} items`}
        </button>
        <button type="button" className="rename-button" onClick={onClose}>
          Cancel
        </button>
      </div>
      <p className="palette-footer">
        <span>Rename by rules</span>
        <span>Enter renames, Esc closes</span>
      </p>
    </dialog>
  );
}
