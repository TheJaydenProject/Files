import { expect, test } from "bun:test";
import { JSDOM } from "jsdom";
import { renderToStaticMarkup } from "react-dom/server";
import { ExitAskDialog } from "../features/capture/exit-ask-dialog";
import { ConfirmQuestion } from "../features/ops/confirm-dialog";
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
