import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { ExitAskFace } from "./exit-ask-dialog";
import { TrimDialog } from "./trim-dialog";

const RECORDING = {
  path: "C:\\Captures\\2026-12\\clip.mp4",
  info: {
    name: "clip.mp4",
    width: 320,
    height: 240,
    fps: 10,
    durationMs: 4_033,
    keyframesMs: [0, 1_000, 2_000, 3_000],
    filmstrip: [
      { tsMs: 0, picture: "data:," },
      { tsMs: 1_000, picture: "data:," },
    ],
  },
};

const noop = () => {};

test("the trim dialog's key frames aren't toggles, and its keys are written down", () => {
  const html = renderToStaticMarkup(
    <TrimDialog ask={RECORDING} onClose={noop} />,
  );
  // aria-pressed would say "on" for frames merely inside the range.
  expect(html).not.toContain("aria-pressed");
  expect(html).toContain("Shift+Enter");
  // One polite live region instead of an alert that speaks at every keystroke.
  expect(html).toContain('role="status"');
  expect(html).not.toContain('role="alert"');
  // The end shows the recording's real end, not rounded to a tenth.
  expect(html).toContain('value="4.033"');
});

test("exit.ask's faces are announced: stopping politely, the failure at once", () => {
  const stopping = renderToStaticMarkup(
    <ExitAskFace
      failure={null}
      isStopping={true}
      firstRef={{ current: null }}
      onStop={noop}
      onCancel={noop}
    />,
  );
  expect(stopping).toMatch(/role="status"[^>]*>Stopping the recording…</);
  const failed = renderToStaticMarkup(
    <ExitAskFace
      failure="The recording didn't stop in time, so Files stayed open to keep it."
      isStopping={false}
      firstRef={{ current: null }}
      onStop={noop}
      onCancel={noop}
    />,
  );
  expect(failed).toMatch(
    /role="alert"[^>]*>The recording didn&#x27;t stop in time/,
  );
  expect(failed).toContain("Files did not exit");
});
