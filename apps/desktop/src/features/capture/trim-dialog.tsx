import { type KeyboardEvent, useRef, useState } from "react";
import { useModalDialog } from "../../components/use-modal-dialog";
import "../palette/palette.css";
import "./capture.css";
import { type RecordingAsk, trimRecording } from "./capture-actions";
import {
  clickRange,
  clockText,
  keyframeWarning,
  parseSeconds,
  secondsText,
  trimAnnouncement,
  trimHeader,
  validateTrim,
} from "./trim-model";

interface TrimDialogProps {
  ask: RecordingAsk;
  onClose(): void;
}

/**
 * Trim the recording… (DESIGN Part II `captures.trim`): the key frames as a filmstrip,
 * "Click to start, Shift+click to end", the start and end in seconds as typed, the rule
 * when they don't fit, and the warning when the start isn't a key frame (that trim is
 * encoded again; one from a key frame is copied as stored).
 */
export function TrimDialog({ ask, onClose }: TrimDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const startRef = useRef<HTMLInputElement>(null);
  const { info } = ask;
  // The fields keep what was typed; the trim takes exactly that.
  const [startText, setStartText] = useState(secondsText(0));
  const [endText, setEndText] = useState(secondsText(info.durationMs));
  useModalDialog(dialogRef, startRef);

  const startMs = parseSeconds(startText);
  const endMs = parseSeconds(endText);
  const range = {
    startMs: startMs ?? 0,
    endMs: endMs ?? info.durationMs,
  };
  const stripTimes = info.filmstrip.map((f) => f.tsMs);
  const problem = validateTrim(startMs, endMs, info.durationMs);
  const warning =
    problem === null ? keyframeWarning(range.startMs, info.keyframesMs) : null;

  const trim = () => {
    if (problem !== null) return;
    void trimRecording(ask, range);
    onClose();
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDialogElement>) => {
    // The dialog is modal: the window's own keys wait for it.
    e.stopPropagation();
    if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
    if (e.target instanceof HTMLButtonElement) return;
    e.preventDefault();
    trim();
  };

  return (
    <dialog
      ref={dialogRef}
      className="palette"
      aria-labelledby="trim-header"
      aria-describedby="trim-problem"
      onKeyDown={onKeyDown}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <h2 id="trim-header" className="capture-header">
        {trimHeader(
          info.name,
          range.startMs,
          range.endMs,
          info.width,
          info.height,
        )}
      </h2>
      <fieldset className="capture-strip" aria-label="Key frames">
        {info.filmstrip.map((frame, index) => {
          const isInside =
            frame.tsMs >= range.startMs && frame.tsMs < range.endMs;
          return (
            <button
              key={frame.tsMs}
              type="button"
              className="capture-frame"
              data-inside={isInside ? "" : undefined}
              aria-label={`Key frame at ${clockText(frame.tsMs)}${isInside ? ", in the trim" : ""}`}
              aria-keyshortcuts="Enter Shift+Enter"
              title={clockText(frame.tsMs)}
              onClick={(e) => {
                const next = clickRange(
                  range,
                  stripTimes,
                  info.durationMs,
                  index,
                  e.shiftKey,
                );
                setStartText(secondsText(next.startMs));
                setEndText(secondsText(next.endMs));
              }}
            >
              <img src={frame.picture} alt="" />
            </button>
          );
        })}
      </fieldset>
      <p className="capture-note">
        Click to start, Shift+click to end; on a key frame, Enter starts and
        Shift+Enter ends.
      </p>
      <div className="capture-fields">
        <label className="capture-field">
          Start (s)
          <input
            ref={startRef}
            type="number"
            min={0}
            max={info.durationMs / 1000}
            step={0.1}
            value={startText}
            onChange={(e) => setStartText(e.target.value)}
          />
        </label>
        <label className="capture-field">
          End (s)
          <input
            type="number"
            min={0}
            max={info.durationMs / 1000}
            step={0.1}
            value={endText}
            onChange={(e) => setEndText(e.target.value)}
          />
        </label>
      </div>
      <p id="trim-problem" className="palette-empty">
        {problem ?? warning ?? ""}
      </p>
      <p className="capture-live" role="status">
        {trimAnnouncement(problem, warning)}
      </p>
      <div className="capture-buttons">
        <button
          type="button"
          className="button"
          data-default
          disabled={problem !== null}
          onClick={trim}
        >
          Trim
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
