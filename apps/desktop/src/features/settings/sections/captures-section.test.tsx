import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import type { Config_Serialize } from "../../../bindings";
import { CapturesSection } from "./captures-section";

const CAPTURES = {
  keys: true,
  at_login: false,
  snip: false,
  copy_recordings: false,
  gif_fps: 15,
  gif_offer_mb: 8,
  max_fps: 60,
  follow_window: true,
  size: "1280x720",
  audio_two_tracks: false,
  keep_awake: 0,
  folder: "",
  ffmpeg: "",
};

const render = (folder: string) =>
  renderToStaticMarkup(
    <CapturesSection
      config={
        { captures: { ...CAPTURES, folder } } as unknown as Config_Serialize
      }
      isShown={() => true}
      save={() => {}}
      saveError={null}
      saveFolder={async () => null}
    />,
  );

test("Settings, Captures has Part II's folder row and the PNG line", () => {
  const html = render("");
  expect(html).toContain("Captures folder…");
  expect(html).toContain("Captures in your Pictures folder");
  expect(html).toContain("Transparent pictures are always PNG.");
  // A folder of the person's own shows as it is.
  expect(render("D:\\Shots")).toContain("D:\\Shots");
});
