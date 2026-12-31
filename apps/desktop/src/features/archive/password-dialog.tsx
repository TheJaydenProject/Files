import { type KeyboardEvent, useRef, useState } from "react";
import { useModalDialog } from "../../components/use-modal-dialog";
import { tabTitle } from "../frame/tabs-model";
import "../palette/palette.css";
import "./archive.css";
import {
  answerPassword,
  giveUpPasswords,
  useCurrentAsk,
} from "./password-queue";

/**
 * archive.password (DESIGN Part II "Dialogs"): an encrypted archive's password, asked
 * for one archive at a time, saying "Wrong password" after a refused one; "Use for the
 * others" answers every archive waiting, and Esc gives up on them all.
 */
export function PasswordDialog() {
  const ask = useCurrentAsk();
  if (ask === null) return null;
  // A new ask, or the same archive after a wrong password, starts a fresh box.
  return (
    <PasswordAsk
      key={`${ask.file}|${ask.wasWrong}`}
      file={ask.file}
      wasWrong={ask.wasWrong}
    />
  );
}

export function PasswordAsk({
  file,
  wasWrong,
}: {
  file: string;
  wasWrong: boolean;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const [text, setText] = useState("");
  const [forOthers, setForOthers] = useState(false);
  useModalDialog(dialogRef, inputRef);
  const name = tabTitle(file);

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key !== "Enter" || e.nativeEvent.isComposing || text === "") return;
    e.preventDefault();
    answerPassword(text, forOthers);
  };

  return (
    <dialog
      ref={dialogRef}
      className="palette"
      aria-labelledby="password-label"
      onCancel={(e) => {
        e.preventDefault();
        giveUpPasswords();
      }}
    >
      <input
        ref={inputRef}
        type="password"
        className="palette-input"
        aria-labelledby="password-label"
        aria-describedby="password-problem"
        aria-invalid={wasWrong}
        placeholder={`Password for ${name}`}
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={onKeyDown}
        spellCheck={false}
        autoComplete="off"
      />
      <label className="password-others">
        <input
          type="checkbox"
          checked={forOthers}
          onChange={(e) => setForOthers(e.target.checked)}
        />
        Use for the others
      </label>
      <p id="password-problem" className="palette-empty" role="alert">
        {wasWrong ? "Wrong password" : ""}
      </p>
      <p className="palette-footer">
        <span id="password-label">Password for {name}</span>
        <span>Enter opens it, Esc gives up</span>
      </p>
    </dialog>
  );
}
