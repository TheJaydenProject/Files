import { useState } from "react";
import { mediaProblem } from "./preview-model";

interface MediaPreviewProps {
  kind: "video" | "audio";
  name: string;
  /** The file's files-file URL: the player asks it for parts as it plays and seeks. */
  url: string;
  /** HTMLMediaElement's canPlayType; tests pass their own. */
  canPlayType?: (mime: string) => string;
  /** Opens the file in the program Windows opens it with. */
  onOpenInApp(): void;
}

/** What the WebView says it plays. */
function webViewPlays(kind: "video" | "audio"): (mime: string) => string {
  return (mime) => document.createElement(kind).canPlayType(mime);
}

/**
 * Video and sound in the preview panel (B-27): played with the WebView's own controls,
 * read a part at a time. A kind the WebView can't play, or a file it fails on (a codec
 * it lacks), says so and offers the file's own program.
 */
export function MediaPreview({
  kind,
  name,
  url,
  canPlayType,
  onOpenInApp,
}: MediaPreviewProps) {
  const [failed, setFailed] = useState(false);
  const problem = failed
    ? "WebView2 couldn't play this file."
    : mediaProblem(name, canPlayType ?? webViewPlays(kind));
  if (problem !== null) {
    return (
      <div className="preview-message">
        <p>{problem}</p>
        <button type="button" className="button" onClick={onOpenInApp}>
          Open in its app
        </button>
      </div>
    );
  }
  const shared = {
    className: "preview-media",
    src: url,
    controls: true,
    preload: "metadata",
    "aria-label": name,
    onError: () => setFailed(true),
  } as const;
  // People's own recordings and songs have no captions to give.
  return kind === "video" ? <video {...shared} /> : <audio {...shared} />;
}
