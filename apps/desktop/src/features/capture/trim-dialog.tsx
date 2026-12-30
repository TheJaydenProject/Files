import { type KeyboardEvent, useRef, useState } from "react";
import { useModalDialog } from "../../components/use-modal-dialog";
import "../palette/palette.css";
import "./capture.css";
import { type RecordingAsk, trimRecording } from "./capture-actions";
import {
  clickRange,
  clockText,
  keyframeWarning,
  type TrimRange,
  trimHeader,
  validateTrim,
} from "./trim-model";

interface TrimDialogProps {
  ask: RecordingAsk;
  onClose(): void;
}

/** Seconds as the fields show them, to a tenth. */
const seconds = (ms: number) => Math.round(ms / 100) / 10;

/**
 * Trim the recording… (DESIGN Part II `captures.trim`): the key frames as a filmstrip,
 * "Click to start, Shift+click to end", the start and end to a tenth of a second, the
 * rule when they don't fit, and the warning when the start isn't a key frame (that trim
 * is encoded again; one from a key frame is copied as stored).
 */
export function TrimDialog({ ask, onClose }: TrimDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const startRef = useRef<HTMLInputElement>(null);
  const { info } = ask;
  const [range, setRange] = useState<TrimRange>({
    startMs: 0,
    endMs: info.durationMs,
  });
  useModalDialog(dialogRef, startRef);

  const stripTimes = info.filmstrip.map((f) => f.tsMs);
  const problem = validateTrim(range.startMs, range.endMs, info.durationMs);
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
        {info.filmstrip.map((frame, index) => (
          <button
            key={frame.tsMs}
            type="button"
            className="capture-frame"
            aria-pressed={
              frame.tsMs >= range.startMs && frame.tsMs < range.endMs
            }
            aria-label={`Key frame at ${clockText(frame.tsMs)}`}
            title={clockText(frame.tsMs)}
            onClick={(e) =>
              setRange(
                clickRange(
                  range,
                  stripTimes,
                  info.durationMs,
                  index,
                  e.shiftKey,
                ),
              )
            }
          >
            <img src={frame.picture} alt="" />
          </button>
        ))}
      </fieldset>
      <p className="capture-note">Click to start, Shift+click to end</p>
      <div className="capture-fields">
        <label className="capture-field">
          Start (s)
          <input
            ref={startRef}
            type="number"
            min={0}
            max={seconds(info.durationMs)}
            step={0.1}
            value={seconds(range.startMs)}
            onChange={(e) =>
              setRange({
                ...range,
                startMs: Math.round(Number(e.target.value) * 1000),
              })
            }
          />
        </label>
        <label className="capture-field">
          End (s)
          <input
            type="number"
            min={0}
            max={seconds(info.durationMs)}
            step={0.1}
            value={seconds(range.endMs)}
            onChange={(e) =>
              setRange({
                ...range,
                endMs: Math.round(Number(e.target.value) * 1000),
              })
            }
          />
        </label>
      </div>
      <p id="trim-problem" className="palette-empty" role="alert">
        {problem ?? warning ?? ""}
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
