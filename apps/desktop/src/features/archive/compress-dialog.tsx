import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import type { ArchiveFormat } from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import { tabTitle } from "../frame/tabs-model";
import "../palette/palette.css";
import "./archive.css";
import { type CompressAsk, runCompress } from "./archive-actions";
import { itemsWord } from "./archive-model";

interface CompressDialogProps {
  ask: CompressAsk;
  onClose(): void;
}

/**
 * Compress to zip or 7z… (DESIGN Part II `archive.compress`): the archive's name, zip or
 * 7z, and where it goes, "This pane's folder (…)" or "The other pane's folder (…)"; the
 * footer says how many items and that archives are made only on the local disk. Enter
 * makes it; a refusal stays, with the reason below.
 */
export function CompressDialog({ ask, onClose }: CompressDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const [name, setName] = useState(ask.name);
  const [format, setFormat] = useState<ArchiveFormat>("zip");
  const [isOther, setIsOther] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useModalDialog(dialogRef, inputRef);
  // The name starts chosen, so typing replaces it.
  useEffect(() => {
    inputRef.current?.select();
  }, []);

  const folder = isOther && ask.other !== null ? ask.other : ask.here;

  const start = async () => {
    if (name.trim() === "") return;
    let refusal: string | null = null;
    const isRunning = await runCompress(
      { items: ask.items, folder, name, format },
      (message) => {
        refusal = message;
      },
    );
    if (isRunning) onClose();
    else setError(refusal);
  };

  // Enter makes it from the name box and from the choices alike.
  const onKeyDown = (e: KeyboardEvent<HTMLDialogElement>) => {
    if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
    e.preventDefault();
    void start();
  };

  const choose = (change: () => void) => {
    change();
    setError(null);
  };

  return (
    <dialog
      ref={dialogRef}
      className="palette"
      aria-labelledby="compress-label"
      onKeyDown={onKeyDown}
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
        aria-label="Archive name"
        aria-describedby="compress-problem"
        aria-invalid={error !== null}
        placeholder="Archive name"
        value={name}
        onChange={(e) => {
          setName(e.target.value);
          setError(null);
        }}
        spellCheck={false}
        autoComplete="off"
      />
      <fieldset className="archive-choices">
        <legend>Kind</legend>
        <label className="archive-choice">
          <input
            type="radio"
            className="archive-radio"
            name="compress-format"
            checked={format === "zip"}
            onChange={() => choose(() => setFormat("zip"))}
          />
          Zip
        </label>
        <label className="archive-choice">
          <input
            type="radio"
            className="archive-radio"
            name="compress-format"
            checked={format === "sevenZ"}
            onChange={() => choose(() => setFormat("sevenZ"))}
          />
          7z
        </label>
      </fieldset>
      <fieldset className="archive-choices">
        <legend>Make it in</legend>
        <label className="archive-choice">
          <input
            type="radio"
            className="archive-radio"
            name="compress-where"
            checked={!isOther}
            onChange={() => choose(() => setIsOther(false))}
          />
          This pane's folder ({tabTitle(ask.here)})
        </label>
        <label className="archive-choice">
          <input
            type="radio"
            className="archive-radio"
            name="compress-where"
            checked={isOther && ask.other !== null}
            disabled={ask.other === null}
            onChange={() => choose(() => setIsOther(true))}
          />
          The other pane's folder (
          {ask.other === null ? "none on the local disk" : tabTitle(ask.other)})
        </label>
      </fieldset>
      <p id="compress-problem" className="palette-empty" role="alert">
        {error ?? ""}
      </p>
      <p className="palette-footer">
        <span id="compress-label">
          {ask.count === null ? "Compress" : `Compress ${itemsWord(ask.count)}`}{" "}
          · Files makes archives only on the local disk
        </span>
        <span>Enter makes it, Esc closes</span>
      </p>
    </dialog>
  );
}
