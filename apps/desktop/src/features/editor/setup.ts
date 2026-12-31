import {
  defaultKeymap,
  history,
  historyKeymap,
  indentWithTab,
} from "@codemirror/commands";
import {
  bracketMatching,
  HighlightStyle,
  indentOnInput,
  indentUnit,
  StreamLanguage,
  syntaxHighlighting,
  syntaxTree,
} from "@codemirror/language";
import { highlightSelectionMatches, search } from "@codemirror/search";
import {
  Compartment,
  countColumn,
  EditorSelection,
  EditorState,
  type Extension,
} from "@codemirror/state";
import {
  crosshairCursor,
  Decoration,
  type DecorationSet,
  drawSelection,
  EditorView,
  GutterMarker,
  gutter,
  highlightActiveLine,
  highlightActiveLineGutter,
  highlightSpecialChars,
  keymap,
  lineNumbers,
  MatchDecorator,
  rectangularSelection,
  ViewPlugin,
  type ViewUpdate,
} from "@codemirror/view";
import { tags } from "@lezer/highlight";
import { showMinimap } from "@replit/codemirror-minimap";
import { vim } from "@replit/codemirror-vim";
import type { EditorConfig_Serialize } from "../../bindings";

/** What the extensions need to know of the file in a tab. */
export interface EditorFile {
  /** The language by the file's name: "json", "markdown", "rust"... or "text". */
  language: string;
  readOnly: boolean;
  /** Mixed line ends: lines split on LF only, so every CR is kept as it was. */
  keepsCr: boolean;
  /** The file's own indent, found when it opened ("  ", "\t"); null for the settings'. */
  indent?: string | null;
  /** The file kind's format mode is on (for Markdown: headings, code and tables styled). */
  formatOn?: boolean;
  /** The tab's name, which names its text box for screen readers. */
  name?: string;
}

/** The text box's own attributes: a name ("Text of notes.txt"), and a tab stop axe and
 * screen readers count, so the scrolling region around it has something to focus. */
export function textAttributes(name: string): Record<string, string> {
  return { "aria-label": `Text of ${name}`, tabindex: "0" };
}

/**
 * `listchars` (vim's spelling, Part II): the character drawn at a tab and on trailing
 * spaces; null where the setting doesn't name one.
 */
export function parseListchars(text: string): {
  tab: string | null;
  trail: string | null;
} {
  const found: { tab: string | null; trail: string | null } = {
    tab: null,
    trail: null,
  };
  // A comma escaped with a backslash is part of a value.
  for (const part of text.split(/(?<!\\),/)) {
    const at = part.indexOf(":");
    if (at < 0) continue;
    const name = part.slice(0, at).trim();
    const value = part.slice(at + 1).replace(/\\,/g, ",");
    const first = [...value][0] ?? null;
    if (name === "tab") found.tab = first;
    else if (name === "trail") found.trail = first;
  }
  return found;
}

/** Spaces an indent takes: `shiftwidth`, or a tabstop when it's 0 (vim's rule), 1 to 16. */
export function indentWidth(settings: {
  shiftwidth: number;
  tabstop: number;
}): number {
  const width =
    settings.shiftwidth === 0 ? settings.tabstop : settings.shiftwidth;
  return clamp(width, 1, 16);
}

/** `softtabstop`: the spaces Tab inserts at `column` to reach the next stop. */
export function softTabSpaces(column: number, softtabstop: number): number {
  return softtabstop - (column % softtabstop);
}

/** `softtabstop`: what Backspace deletes after `before` (the line up to the cursor):
 * spaces back to the stop before, or one character when no space is there. */
export function softBackspace(
  before: string,
  softtabstop: number,
  tabSize: number,
): number {
  const spaces = before.length - before.trimEnd().length;
  if (spaces === 0 || !before.endsWith(" ")) return 1;
  let column = 0;
  for (const c of before) {
    column =
      c === "\t" ? (Math.floor(column / tabSize) + 1) * tabSize : column + 1;
  }
  const back = column % softtabstop || softtabstop;
  const trailing = before.length - before.replace(/ +$/, "").length;
  return Math.max(1, Math.min(back, trailing));
}

/**
 * `softtabstop` where indents are spaces: Tab (with nothing selected) inserts spaces to
 * the next stop, Backspace after spaces takes them back to the stop before. Anything
 * else (a selection, Backspace after text or at a line's start) goes to the usual keys.
 */
function softTabs(softtabstop: number, tabSize: number): Extension {
  const isEmpty = (view: EditorView) =>
    view.state.selection.ranges.every((r) => r.empty);
  const before = (view: EditorView, head: number) => {
    const line = view.state.doc.lineAt(head);
    return line.text.slice(0, head - line.from);
  };
  return keymap.of([
    {
      key: "Tab",
      run: (view) => {
        if (!isEmpty(view)) return false;
        const changes = view.state.changeByRange((range) => {
          const column = countColumn(before(view, range.head), tabSize);
          const spaces = " ".repeat(softTabSpaces(column, softtabstop));
          return {
            changes: { from: range.head, insert: spaces },
            range: EditorSelection.cursor(range.head + spaces.length),
          };
        });
        view.dispatch(changes, { scrollIntoView: true, userEvent: "input" });
        return true;
      },
    },
    {
      key: "Backspace",
      run: (view) => {
        const heads = view.state.selection.ranges.map((r) => r.head);
        if (
          !isEmpty(view) ||
          heads.some((h) => !before(view, h).endsWith(" "))
        ) {
          return false;
        }
        const changes = view.state.changeByRange((range) => {
          const n = softBackspace(
            before(view, range.head),
            softtabstop,
            tabSize,
          );
          return {
            changes: { from: range.head - n, to: range.head },
            range: EditorSelection.cursor(range.head - n),
          };
        });
        view.dispatch(changes, { userEvent: "delete.backward" });
        return true;
      },
    },
  ]);
}

/** The status line's indent: the file's own when found, else the settings'. */
export function indentLabel(
  settings: { expandtab: boolean; shiftwidth: number; tabstop: number },
  detected: string | null,
): string {
  const spaces = (n: number) => (n === 1 ? "1 space" : `${n} spaces`);
  if (detected !== null) {
    return detected.includes("\t") ? "Tabs" : spaces(detected.length);
  }
  return settings.expandtab ? spaces(indentWidth(settings)) : "Tabs";
}

/** Whether lines wrap: Markdown by `wrap_prose`, every other file by `wrap`. */
export function wrapsFor(
  settings: { wrap: boolean; wrap_prose: boolean },
  language: string,
): boolean {
  return language === "markdown" ? settings.wrap_prose : settings.wrap;
}

const clamp = (n: number, low: number, high: number) =>
  Math.min(high, Math.max(low, Math.round(n)));

/** The font: "system" is the system's monospaced one. */
function fontOf(font: string): string {
  const fallback = '"Cascadia Mono", Consolas, "Courier New", monospace';
  return font.trim() === "" || font === "system"
    ? fallback
    : `"${font.replace(/"/g, "")}", ${fallback}`;
}

class NumberMarker extends GutterMarker {
  constructor(readonly text: string) {
    super();
  }
  override eq(other: NumberMarker): boolean {
    return other.text === this.text;
  }
  override toDOM(): Node {
    return document.createTextNode(this.text);
  }
}

/**
 * Relative numbers (`relativenumber`): each line's distance from the cursor's, which
 * shows its own number when `number` is on too (vim's hybrid), else 0.
 */
function relativeNumbers(showsOwn: boolean): Extension {
  return gutter({
    class: "cm-lineNumbers",
    lineMarker(view, line) {
      const doc = view.state.doc;
      const n = doc.lineAt(line.from).number;
      const at = doc.lineAt(view.state.selection.main.head).number;
      const text =
        n === at ? (showsOwn ? String(n) : "0") : String(Math.abs(n - at));
      return new NumberMarker(text);
    },
    lineMarkerChange: (update) => update.selectionSet || update.docChanged,
    initialSpacer: (view) => new NumberMarker(String(view.state.doc.lines)),
  });
}

function numbersFor(settings: EditorConfig_Serialize): Extension {
  if (settings.relativenumber) return relativeNumbers(settings.number);
  return settings.number ? lineNumbers() : [];
}

const tabMark = Decoration.mark({ class: "cm-list-tab" });
const trailMark = Decoration.mark({ class: "cm-list-trail" });
/** Trailing spaces and tabs first, so a run at a line's end reads as trailing. */
const listDecorator = new MatchDecorator({
  regexp: /[ \t]+$|\t/g,
  decoration: (match) => (match[0] === "\t" ? tabMark : trailMark),
});

const listPlugin = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet;
    constructor(view: EditorView) {
      this.decorations = listDecorator.createDeco(view);
    }
    update(update: ViewUpdate) {
      this.decorations = listDecorator.updateDeco(update, this.decorations);
    }
  },
  { decorations: (plugin) => plugin.decorations },
);

/** `list`: tabs drawn with listchars' tab character, trailing spaces dotted. */
function listChars(text: string): Extension {
  const chars = parseListchars(text);
  return [
    listPlugin,
    EditorView.theme({
      ".cm-list-tab": { position: "relative" },
      ".cm-list-tab::before":
        chars.tab === null
          ? {}
          : {
              content: JSON.stringify(chars.tab),
              position: "absolute",
              left: "0",
              color: "var(--muted)",
            },
      ".cm-list-trail":
        chars.trail === null
          ? {}
          : {
              backgroundImage:
                "radial-gradient(circle, var(--muted) 1px, transparent 1.5px)",
              backgroundSize: "1ch 100%",
              backgroundRepeat: "repeat-x",
              backgroundPosition: "left center",
            },
    }),
  ];
}

/** Syntax colours from editor.css, which sets them for the dark and light themes. */
const highlightStyle = HighlightStyle.define([
  {
    tag: [tags.keyword, tags.controlKeyword, tags.moduleKeyword],
    color: "var(--syn-keyword)",
  },
  {
    tag: [tags.string, tags.special(tags.string), tags.regexp],
    color: "var(--syn-string)",
  },
  {
    tag: [tags.number, tags.bool, tags.null, tags.atom],
    color: "var(--syn-number)",
  },
  {
    tag: [tags.comment, tags.lineComment, tags.blockComment],
    color: "var(--syn-comment)",
    fontStyle: "italic",
  },
  {
    tag: [tags.function(tags.variableName), tags.function(tags.propertyName)],
    color: "var(--syn-function)",
  },
  {
    tag: [tags.typeName, tags.className, tags.namespace],
    color: "var(--syn-type)",
  },
  {
    tag: [tags.propertyName, tags.attributeName],
    color: "var(--syn-property)",
  },
  { tag: tags.heading, color: "var(--syn-heading)", fontWeight: "bold" },
  {
    tag: [tags.link, tags.url],
    color: "var(--syn-link)",
    textDecoration: "underline",
  },
  { tag: tags.emphasis, fontStyle: "italic" },
  { tag: tags.strong, fontWeight: "bold" },
  { tag: tags.monospace, color: "var(--syn-code)" },
  { tag: tags.invalid, color: "var(--error)" },
]);

/** Markdown's format mode (Part II): headings by their level, inline code and quotes. */
const markdownStyle = HighlightStyle.define([
  { tag: tags.heading1, fontSize: "1.6em", fontWeight: "bold" },
  { tag: tags.heading2, fontSize: "1.4em", fontWeight: "bold" },
  { tag: tags.heading3, fontSize: "1.2em", fontWeight: "bold" },
  {
    tag: [tags.heading4, tags.heading5, tags.heading6],
    fontWeight: "bold",
  },
  {
    tag: tags.monospace,
    backgroundColor: "rgb(127 127 127 / 18%)",
    borderRadius: "3px",
  },
  { tag: tags.quote, fontStyle: "italic", color: "var(--muted)" },
]);

const tableLine = Decoration.line({ class: "cm-md-table" });

/** A Markdown table's lines in a fixed-width font, so its columns line up. */
const markdownTables = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet;
    constructor(view: EditorView) {
      this.decorations = tableLines(view);
    }
    update(update: ViewUpdate) {
      if (update.docChanged || update.viewportChanged) {
        this.decorations = tableLines(update.view);
      }
    }
  },
  { decorations: (plugin) => plugin.decorations },
);

function tableLines(view: EditorView): DecorationSet {
  const starts = new Set<number>();
  for (const { from, to } of view.visibleRanges) {
    syntaxTree(view.state).iterate({
      from,
      to,
      enter: (node) => {
        if (node.name !== "Table") return;
        let at = node.from;
        while (at <= node.to) {
          const line = view.state.doc.lineAt(at);
          starts.add(line.from);
          at = line.to + 1;
        }
        return false;
      },
    });
  }
  return Decoration.set(
    [...starts].sort((a, b) => a - b).map((from) => tableLine.range(from)),
  );
}

function markdownLook(): Extension {
  return [
    syntaxHighlighting(markdownStyle),
    markdownTables,
    EditorView.theme({
      ".cm-content": {
        fontFamily: '"Segoe UI Variable Text", "Segoe UI", sans-serif',
      },
      ".cm-md-table": { fontFamily: '"Cascadia Mono", Consolas, monospace' },
    }),
  ];
}

/** The slot a tab's language goes in once its pack has loaded. */
export const languageSlot = new Compartment();
const loading = new Map<string, Promise<Extension>>();
const loaded = new Map<string, Extension>();

/** A language's pack, loaded once, on demand (most windows never need most of them). */
export function loadLanguage(language: string): Promise<Extension> {
  let found = loading.get(language);
  if (found === undefined) {
    found = importLanguage(language)
      .catch((e: unknown) => {
        console.error(`The ${language} language didn't load:`, e);
        return [];
      })
      .then((extension) => {
        loaded.set(language, extension);
        return extension;
      });
    loading.set(language, found);
  }
  return found;
}

async function importLanguage(language: string): Promise<Extension> {
  switch (language) {
    case "json":
    case "jsonl":
      return (await import("@codemirror/lang-json")).json();
    case "markdown":
      return (await import("@codemirror/lang-markdown")).markdown();
    case "javascript":
      return (await import("@codemirror/lang-javascript")).javascript();
    case "jsx":
      return (await import("@codemirror/lang-javascript")).javascript({
        jsx: true,
      });
    case "typescript":
      return (await import("@codemirror/lang-javascript")).javascript({
        typescript: true,
      });
    case "tsx":
      return (await import("@codemirror/lang-javascript")).javascript({
        jsx: true,
        typescript: true,
      });
    case "rust":
      return (await import("@codemirror/lang-rust")).rust();
    case "python":
      return (await import("@codemirror/lang-python")).python();
    case "css":
      return (await import("@codemirror/lang-css")).css();
    case "html":
      return (await import("@codemirror/lang-html")).html();
    case "xml":
      return (await import("@codemirror/lang-xml")).xml();
    case "cpp":
      return (await import("@codemirror/lang-cpp")).cpp();
    case "java":
      return (await import("@codemirror/lang-java")).java();
    case "sql":
      return (await import("@codemirror/lang-sql")).sql();
    case "yaml":
      return (await import("@codemirror/lang-yaml")).yaml();
    case "go":
      return (await import("@codemirror/lang-go")).go();
    case "php":
      return (await import("@codemirror/lang-php")).php();
    case "powershell":
      return StreamLanguage.define(
        (await import("@codemirror/legacy-modes/mode/powershell")).powerShell,
      );
    case "shell":
      return StreamLanguage.define(
        (await import("@codemirror/legacy-modes/mode/shell")).shell,
      );
    case "toml":
      return StreamLanguage.define(
        (await import("@codemirror/legacy-modes/mode/toml")).toml,
      );
    case "ini":
      return StreamLanguage.define(
        (await import("@codemirror/legacy-modes/mode/properties")).properties,
      );
    case "dockerfile":
      return StreamLanguage.define(
        (await import("@codemirror/legacy-modes/mode/dockerfile")).dockerFile,
      );
    default:
      return [];
  }
}

/** The minimap (`minimap`, Alt+M): blocks for the text, the view's part outlined. */
const minimap = showMinimap.compute([], () => ({
  create: () => ({ dom: document.createElement("div") }),
  displayText: "blocks",
  showOverlay: "always",
}));

/** CodeMirror's extensions for a tab, from `[editor]` (Part II "Editor settings") and the file. */
export function buildExtensions(
  settings: EditorConfig_Serialize,
  file: EditorFile,
): Extension[] {
  const unit =
    file.indent ??
    (settings.expandtab ? " ".repeat(indentWidth(settings)) : "\t");
  // vim's softtabstop with spaces; a file indented with tabs keeps its Tab key.
  const isSoftTabbing = settings.softtabstop > 0 && unit !== "\t";
  return [
    // First, so vim sees a key before the other keymaps (the window's own keys come
    // earlier still, from its capture listener).
    settings.vim ? vim({ status: true }) : [],
    EditorView.contentAttributes.of(textAttributes(file.name ?? "the file")),
    numbersFor(settings),
    settings.cursorline
      ? [highlightActiveLine(), highlightActiveLineGutter()]
      : [],
    highlightSpecialChars(),
    history(),
    drawSelection(),
    EditorState.allowMultipleSelections.of(true),
    rectangularSelection(),
    crosshairCursor(),
    indentOnInput(),
    bracketMatching(),
    syntaxHighlighting(highlightStyle),
    highlightSelectionMatches(),
    search({ top: true, caseSensitive: !settings.ignorecase }),
    isSoftTabbing
      ? softTabs(
          clamp(settings.softtabstop, 1, 16),
          clamp(settings.tabstop, 1, 16),
        )
      : [],
    keymap.of([...defaultKeymap, ...historyKeymap, indentWithTab]),
    indentUnit.of(unit),
    EditorState.tabSize.of(clamp(settings.tabstop, 1, 16)),
    EditorState.readOnly.of(file.readOnly),
    file.keepsCr ? EditorState.lineSeparator.of("\n") : [],
    wrapsFor(settings, file.language) ? EditorView.lineWrapping : [],
    settings.list ? listChars(settings.listchars) : [],
    settings.minimap ? minimap : [],
    languageSlot.of(loaded.get(file.language) ?? []),
    file.formatOn === true && file.language === "markdown"
      ? markdownLook()
      : [],
    EditorView.theme({
      "&": { fontSize: `${clamp(settings.text_size, 8, 32)}px` },
      ".cm-scroller": { fontFamily: fontOf(settings.font) },
    }),
  ];
}
