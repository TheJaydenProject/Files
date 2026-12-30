import {
  defaultKeymap,
  history,
  historyKeymap,
  indentWithTab,
} from "@codemirror/commands";
import { EditorState, type Extension } from "@codemirror/state";
import {
  drawSelection,
  EditorView,
  highlightActiveLine,
  highlightActiveLineGutter,
  highlightSpecialChars,
  keymap,
  lineNumbers,
} from "@codemirror/view";
import type { EditorConfig_Serialize } from "../../bindings";

/** What the extensions need to know of the file in a tab. */
export interface EditorFile {
  /** The language by the file's name: "json", "markdown", "rust"... or "text". */
  language: string;
  readOnly: boolean;
  /** Mixed line ends: lines split on LF only, so every CR is kept as it was. */
  keepsCr: boolean;
}

/** CodeMirror's extensions for a tab, from `[editor]` and the file. */
export function buildExtensions(
  settings: EditorConfig_Serialize,
  file: EditorFile,
): Extension[] {
  return [
    lineNumbers(),
    highlightActiveLineGutter(),
    highlightSpecialChars(),
    history(),
    drawSelection(),
    highlightActiveLine(),
    keymap.of([...defaultKeymap, ...historyKeymap, indentWithTab]),
    EditorState.readOnly.of(file.readOnly),
    file.keepsCr ? EditorState.lineSeparator.of("\n") : [],
    EditorView.theme({
      "&": { fontSize: `${settings.text_size}px` },
    }),
  ];
}
