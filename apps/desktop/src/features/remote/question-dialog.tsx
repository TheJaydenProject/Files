import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import type { NetAnswerDto } from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import "../archive/archive.css";
import "../palette/palette.css";
import "./remote.css";
import { mayAnswer } from "../ops/ops-model";
import {
  answerQuestion,
  enterSubmits,
  type NetAsk,
  questionWords,
  safeFocus,
  useCurrentQuestion,
} from "./net-questions";

/**
 * The Connect dialog's question queue (DESIGN Part II net.dialog): a new host key, a
 * password or passphrase, a server's prompts or an upload clash, one at a time. It opens
 * when a remote place asks and closes after the last answer; Esc answers Cancel.
 */
export function QuestionDialog() {
  const ask = useCurrentQuestion();
  if (ask === null) return null;
  // Each question starts with empty fields.
  return <QuestionAsk key={ask.id} ask={ask} />;
}

/** The monotonic clock, read in effects and handlers only, never while rendering. */
function clockMs(): number {
  return performance.now();
}

export function QuestionAsk({ ask }: { ask: NetAsk }) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const firstRef = useRef<HTMLInputElement & HTMLButtonElement>(null);
  const { question } = ask;
  const words = questionWords(question);
  const focus = safeFocus(question);
  const [isAnswered, setIsAnswered] = useState(false);
  // When it showed: a press from before then, or a held key, answers nothing.
  const shownAt = useRef(Number.POSITIVE_INFINITY);
  useEffect(() => {
    shownAt.current = clockMs();
  }, []);
  const answer = (given: NetAnswerDto, isRepeat = false) => {
    const press = {
      isRepeat,
      shownMs: clockMs() - shownAt.current,
      isAnswered,
    };
    if (!mayAnswer(press)) return;
    setIsAnswered(true);
    answerQuestion(ask.id, given);
  };
  const prompts =
    question.kind === "prompts"
      ? question.prompts
      : question.kind === "password" || question.kind === "passphrase"
        ? [
            {
              text: question.kind === "password" ? "Password" : "Passphrase",
              echo: false,
            },
          ]
        : [];
  const [texts, setTexts] = useState<string[]>(() => prompts.map(() => ""));
  // A server may ask the same words twice: each field gets a key of its own.
  const [keys] = useState<string[]>(() =>
    prompts.map(() => crypto.randomUUID()),
  );
  const [save, setSave] = useState(false);
  useModalDialog(dialogRef, firstRef);

  // Cancel always goes through: it can't hurt.
  const cancel = () => answerQuestion(ask.id, { kind: "cancel" });

  const submit = (isRepeat = false) => {
    if (question.kind === "prompts") {
      answer({ kind: "texts", texts }, isRepeat);
    } else if (words.asksText) {
      answer({ kind: "text", text: texts[0] ?? "", save }, isRepeat);
    }
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDialogElement>) => {
    // The dialog is modal: the window's own keys wait for it, as in the other dialogs.
    // Otherwise Enter on a button here ran Open on the row behind (and Del deleted it).
    e.stopPropagation();
    if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
    const onButton = e.target instanceof HTMLButtonElement;
    if (!enterSubmits({ onButton, asksText: words.asksText })) return;
    e.preventDefault();
    submit(e.repeat);
  };

  return (
    <dialog
      ref={dialogRef}
      className="palette connect-dialog"
      aria-labelledby="question-title"
      aria-describedby="question-detail"
      onKeyDown={onKeyDown}
      onCancel={(e) => {
        e.preventDefault();
        cancel();
      }}
    >
      <p id="question-title" className="question-title">
        {words.title}
      </p>
      <p id="question-detail" className="palette-empty" role="alert">
        {words.detail}
      </p>
      {question.kind === "hostKey" && (
        <p className="question-print">{question.fingerprint}</p>
      )}
      {prompts.length > 0 && (
        <div className="connect-fields">
          {prompts.map((p, i) => (
            <label key={keys[i]} className="connect-field">
              <span>{p.text}</span>
              <input
                ref={i === 0 && focus === "field" ? firstRef : undefined}
                className="connect-input"
                type={p.echo ? "text" : "password"}
                value={texts[i] ?? ""}
                onChange={(e) =>
                  setTexts((all) =>
                    all.map((t, j) => (j === i ? e.target.value : t)),
                  )
                }
                spellCheck={false}
                autoComplete="off"
              />
            </label>
          ))}
        </div>
      )}
      {question.kind === "password" && (
        <label className="password-others">
          <input
            type="checkbox"
            checked={save}
            onChange={(e) => setSave(e.target.checked)}
          />
          Save it in Windows Credential Manager
        </label>
      )}
      <div className="connect-buttons">
        <button
          ref={focus === "cancel" ? firstRef : undefined}
          type="button"
          className="connect-button"
          onClick={cancel}
        >
          Cancel
        </button>
        {question.kind === "hostKey" && (
          <button
            type="button"
            className="connect-button connect-button-main"
            disabled={isAnswered}
            onClick={() => answer({ kind: "yes" })}
          >
            Accept and remember
          </button>
        )}
        {question.kind === "uploadClash" && (
          <>
            <button
              ref={focus === "downloadTheirsAndCompare" ? firstRef : undefined}
              type="button"
              className="connect-button connect-button-main"
              disabled={isAnswered}
              onClick={() =>
                answer({ kind: "choice", choice: "downloadTheirsAndCompare" })
              }
            >
              Download theirs and compare
            </button>
            <button
              type="button"
              className="connect-button"
              disabled={isAnswered}
              onClick={() => answer({ kind: "choice", choice: "keepBoth" })}
            >
              Keep both
            </button>
            <button
              type="button"
              className="connect-button"
              disabled={isAnswered}
              onClick={() =>
                answer({ kind: "choice", choice: "overwriteTheirs" })
              }
            >
              Overwrite theirs
            </button>
          </>
        )}
        {words.asksText && (
          <button
            type="button"
            className="connect-button connect-button-main"
            disabled={isAnswered}
            onClick={() => submit()}
          >
            OK
          </button>
        )}
      </div>
      <p className="palette-footer">
        <span>
          {words.asksText ? "Enter answers, Esc cancels" : "Esc cancels"}
        </span>
      </p>
    </dialog>
  );
}
