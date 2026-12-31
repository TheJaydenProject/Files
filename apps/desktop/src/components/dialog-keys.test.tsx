import { expect, test } from "bun:test";
import { JSDOM } from "jsdom";
import { renderToStaticMarkup } from "react-dom/server";
import type { EditorConfig_Serialize } from "../bindings";
import { ExitAskDialog } from "../features/capture/exit-ask-dialog";
import { EditorSettings } from "../features/editor/editor-settings";
import { FileFinder } from "../features/editor/finder";
import { ConfirmQuestion } from "../features/ops/confirm-dialog";
import { Palette } from "../features/palette/palette";
import { isInDialogKeepingKeys } from "./dialog-keys";

test("a key in a question over the window is the question's, not the editor's", () => {
  // Review H8: the editor's keys listen before anything else on the page, so they ran
  // behind the quit question. Its text and its own dialogs keep their keys.
  const { document } = new JSDOM(
    `<div class="editor">
       <div class="cm-editor"><div class="cm-content" contenteditable="true"></div></div>
       <dialog open class="editor-settings"><input id="setting"></dialog>
     </div>
     <dialog open data-keeps-keys id="question"><button id="cancel">Cancel</button></dialog>`,
  ).window;
  expect(isInDialogKeepingKeys(document.getElementById("cancel"))).toBe(true);
  expect(isInDialogKeepingKeys(document.getElementById("question"))).toBe(true);
  expect(isInDialogKeepingKeys(document.querySelector(".cm-content"))).toBe(
    false,
  );
  expect(isInDialogKeepingKeys(document.getElementById("setting"))).toBe(false);
  expect(isInDialogKeepingKeys(document.body)).toBe(false);
  expect(isInDialogKeepingKeys(null)).toBe(false);
});

test("the editor's own modal dialogs keep every key too: settings, the palette and the file finder", () => {
  // Follow-up 6: in the pane windows every modal dialog keeps its keys (they stop
  // there); the editor's keys listen first, so its dialogs say so with the mark.
  const noop = () => {};
  const settings = renderToStaticMarkup(
    <EditorSettings
      config={{} as EditorConfig_Serialize}
      fileActions={null}
      onClose={noop}
    />,
  );
  const palette = renderToStaticMarkup(
    <Palette items={[]} recent={[]} onRun={noop} onGo={noop} onClose={noop} />,
  );
  const finder = renderToStaticMarkup(
    <FileFinder
      root={String.raw`C:\src`}
      hidden={false}
      onOpen={noop}
      onClose={noop}
    />,
  );
  expect(settings).toContain("data-keeps-keys");
  expect(palette).toContain("data-keeps-keys");
  expect(finder).toContain("data-keeps-keys");
  // The finder is a box over the text, not a <dialog>: the mark counts on any element.
  const { document } = new JSDOM(
    `<div role="dialog" data-keeps-keys><input id="name"></div>`,
  ).window;
  expect(isInDialogKeepingKeys(document.getElementById("name"))).toBe(true);
});

test("the exit questions keep every key: the quit question and exit.ask", () => {
  const quit = renderToStaticMarkup(
    <ConfirmQuestion
      question={{
        message: "A job is still running. Quit anyway?",
        detail: "",
        confirm: "Quit anyway",
        losesWork: true,
      }}
    />,
  );
  const exitAsk = renderToStaticMarkup(<ExitAskDialog onClose={() => {}} />);
  expect(quit).toContain("data-keeps-keys");
  expect(exitAsk).toContain("data-keeps-keys");
});
