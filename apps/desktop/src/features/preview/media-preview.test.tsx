import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { MediaPreview } from "./media-preview";

const plays = (mime: string) =>
  ["video/mp4", "audio/mpeg"].includes(mime) ? "probably" : "";
const noop = () => {};
const URL = "http://files-file.localhost/t0k";

test("a video plays in the panel with its controls, read a part at a time", () => {
  const html = renderToStaticMarkup(
    <MediaPreview
      kind="video"
      name="recording.mp4"
      url={URL}
      canPlayType={plays}
      onOpenInApp={noop}
    />,
  );
  expect(html).toContain("<video");
  expect(html).toContain(`src="${URL}"`);
  expect(html).toContain("controls");
  expect(html).toContain('preload="metadata"');
  expect(html).toContain('aria-label="recording.mp4"');
});

test("a song plays as sound", () => {
  const html = renderToStaticMarkup(
    <MediaPreview
      kind="audio"
      name="song.mp3"
      url={URL}
      canPlayType={plays}
      onOpenInApp={noop}
    />,
  );
  expect(html).toContain("<audio");
  expect(html).not.toContain("<video");
});

test("a kind WebView2 can't play says so, and offers its own app", () => {
  const html = renderToStaticMarkup(
    <MediaPreview
      kind="video"
      name="film.mkv"
      url={URL}
      canPlayType={plays}
      onOpenInApp={noop}
    />,
  );
  expect(html).not.toContain("<video");
  expect(html).toContain("WebView2 can&#x27;t play .mkv files.");
  expect(html).toContain("Open in its app");
  // 13A fix X24 (review B-M2): Narrator hears it as the panel changes to it.
  expect(html).toContain(
    '<p role="status">WebView2 can&#x27;t play .mkv files.</p>',
  );
});
