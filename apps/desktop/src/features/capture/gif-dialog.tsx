import { type KeyboardEvent, useRef, useState } from "react";
import { useModalDialog } from "../../components/use-modal-dialog";
import "../palette/palette.css";
import "./capture.css";
import { makeGifOf, type RecordingAsk } from "./capture-actions";
import { gifHeader, gifHeightFor } from "./trim-model";

interface GifDialogProps {
  ask: RecordingAsk;
  /** `captures.gif_fps`, where the frame rate starts. */
  fps: number;
  onClose(): void;
}

/** GIF frame rates: GIF times frames in hundredths, so 50 at most (D-34). */
const RATES = [10, 15, 20, 25, 30, 50];
/** Where the width starts: GIFs of whole screens grow big. */
const FIRST_WIDTH = 640;
const LARGEST_SIDE = 4096;

/**
 * Make a GIF of the recording… (DESIGN Part II `captures.gif`): "Making a GIF of <file>,
 * W × H, F fps", the width (the height keeps the recording's shape) and the frame rate.
 */
export function GifDialog({ ask, fps, onClose }: GifDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const widthRef = useRef<HTMLInputElement>(null);
  const { info } = ask;
  const [width, setWidth] = useState(Math.min(info.width, FIRST_WIDTH));
  const [rate, setRate] = useState(RATES.includes(fps) ? fps : 15);
  useModalDialog(dialogRef, widthRef);

  const height = gifHeightFor(info.width, info.height, width);
  const fits =
    Number.isInteger(width) &&
    width >= 1 &&
    width <= LARGEST_SIDE &&
    height <= LARGEST_SIDE;

  const make = () => {
    if (!fits) return;
    void makeGifOf(ask, width, height, rate);
    onClose();
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDialogElement>) => {
    // The dialog is modal: the window's own keys wait for it.
    e.stopPropagation();
    if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
    if (e.target instanceof HTMLButtonElement) return;
    e.preventDefault();
    make();
  };

  return (
    <dialog
      ref={dialogRef}
      className="palette"
      aria-labelledby="gif-header"
      aria-describedby="gif-problem"
      onKeyDown={onKeyDown}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <h2 id="gif-header" className="capture-header">
        {gifHeader(info.name, width, height, rate)}
      </h2>
      <div className="capture-fields">
        <label className="capture-field">
          Width
          <input
            ref={widthRef}
            type="number"
            min={1}
            max={LARGEST_SIDE}
            step={1}
            value={width}
            onChange={(e) => setWidth(Math.round(Number(e.target.value)))}
          />
        </label>
        <label className="capture-field">
          Frame rate
          <select
            value={rate}
            onChange={(e) => setRate(Number(e.target.value))}
          >
            {RATES.map((r) => (
              <option key={r} value={r}>
                {r} fps
              </option>
            ))}
          </select>
        </label>
      </div>
      <p id="gif-problem" className="palette-empty" role="alert">
        {fits ? "" : `A GIF is at most ${LARGEST_SIDE} pixels a side.`}
      </p>
      <div className="capture-buttons">
        <button
          type="button"
          className="button"
          data-default
          disabled={!fits}
          onClick={make}
        >
          Make the GIF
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
