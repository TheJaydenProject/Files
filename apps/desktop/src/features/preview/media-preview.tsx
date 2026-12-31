import { type RefObject, useEffect, useRef, useState } from "react";
import { events } from "../../bindings";
import { pauseIfUnseen } from "./media-pause";
import { mediaProblem } from "./preview-model";

/**
 * Pauses the player when nobody can see it (13A fix X3): the window hid to the tray
 * (told by Rust, and by the page's own visibility), or the panel's pane tab or window tab
 * isn't shown, which keeps it mounted but off screen.
 */
function usePauseWhenUnseen(ref: RefObject<HTMLMediaElement | null>) {
  useEffect(() => {
    const media = ref.current;
    if (media === null) return;
    let isOnScreen = true;
    const check = () =>
      pauseIfUnseen(media, { isWindowShown: !document.hidden, isOnScreen });
    const watched = new IntersectionObserver((entries) => {
      isOnScreen = entries.at(-1)?.isIntersecting ?? isOnScreen;
      check();
    });
    watched.observe(media);
    document.addEventListener("visibilitychange", check);
    const hid = events.hidToTray.listen(() => {
      media.pause();
    });
    return () => {
      watched.disconnect();
      document.removeEventListener("visibilitychange", check);
      void hid.then((stop) => stop());
    };
  }, [ref]);
}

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
  const playerRef = useRef<HTMLVideoElement & HTMLAudioElement>(null);
  usePauseWhenUnseen(playerRef);
  const problem = failed
    ? "WebView2 couldn't play this file."
    : mediaProblem(name, canPlayType ?? webViewPlays(kind));
  if (problem !== null) {
    return (
      <div className="preview-message">
        <p role="status">{problem}</p>
        <button type="button" className="button" onClick={onOpenInApp}>
          Open in its app
        </button>
      </div>
    );
  }
  const shared = {
    ref: playerRef,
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
