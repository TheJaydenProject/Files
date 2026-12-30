// The editor settings panel's rows (Part II "Editor settings", Ctrl+, in the editor):
// every `[editor]` key of config.toml, in its group, with its range or its choices.

import type { SettingValue } from "../../bindings";

type Group = "Indent" | "Look" | "Keys" | "Files" | "Bytes";

/** One `[editor]` setting as the editor settings panel shows it. */
export type EditorSettingRow =
  | { key: string; group: Group; label: string; kind: "bool" }
  | {
      key: string;
      group: Group;
      label: string;
      kind: "int";
      min: number;
      max: number;
      unit?: string;
    }
  | {
      key: string;
      group: Group;
      label: string;
      kind: "str";
      /** One character only (the leader). */
      isOneChar?: boolean;
    }
  | {
      key: string;
      group: Group;
      label: string;
      kind: "choice";
      choices: readonly { value: string; label: string }[];
    };

const bool = (group: Group, key: string, label: string): EditorSettingRow => ({
  key,
  group,
  label,
  kind: "bool",
});

export const EDITOR_SETTINGS: readonly EditorSettingRow[] = [
  bool("Indent", "expandtab", "Indent with spaces (expandtab)"),
  {
    key: "shiftwidth",
    group: "Indent",
    label: "Spaces per indent (shiftwidth)",
    kind: "int",
    min: 1,
    max: 16,
  },
  {
    key: "tabstop",
    group: "Indent",
    label: "A tab's width (tabstop)",
    kind: "int",
    min: 1,
    max: 16,
  },
  {
    key: "softtabstop",
    group: "Indent",
    label: "Spaces a Tab inserts in vim (softtabstop, 0 for tabstop)",
    kind: "int",
    min: 0,
    max: 16,
  },
  bool("Indent", "detect_indent", "Find a file's indent when it opens"),
  bool("Look", "number", "Line numbers (number)"),
  bool("Look", "relativenumber", "Relative numbers (relativenumber)"),
  bool("Look", "cursorline", "The cursor's line (cursorline)"),
  bool("Look", "wrap", "Wrap lines (wrap, Alt+Z)"),
  bool("Look", "wrap_prose", "Wrap Markdown"),
  bool("Look", "list", "Show tabs and trailing spaces (list)"),
  {
    key: "listchars",
    group: "Look",
    label: "How they show (listchars)",
    kind: "str",
  },
  bool("Look", "minimap", "Minimap (Alt+M)"),
  bool("Look", "pictures", "Pictures in JSON"),
  {
    key: "text_size",
    group: "Look",
    label: "Text size (Ctrl+= and Ctrl+-, Ctrl+0 resets)",
    kind: "int",
    min: 8,
    max: 32,
    unit: "px",
  },
  { key: "font", group: "Look", label: "Font (system or a name)", kind: "str" },
  bool("Keys", "vim", "Vim keys"),
  {
    key: "leader",
    group: "Keys",
    label: "Leader",
    kind: "str",
    isOneChar: true,
  },
  {
    key: "vimrc",
    group: "Keys",
    label: "Your vimrc (a path; lines Files can't do are listed)",
    kind: "str",
  },
  bool("Keys", "ignorecase", "Find ignores case (ignorecase)"),
  bool("Keys", "smartcase", "…unless the search has capitals (smartcase)"),
  bool("Files", "enter", "Enter opens text files in Files"),
  {
    key: "bound",
    group: "Files",
    label: "Edit files up to (bigger ones open read-only)",
    kind: "int",
    min: 8,
    max: 1024,
    unit: "MB",
  },
  bool("Files", "trim_on_save", "Trim trailing spaces on save"),
  bool("Files", "final_newline", "End the file with a line break on save"),
  {
    key: "new_eol",
    group: "Files",
    label: "Line endings of a new file",
    kind: "choice",
    choices: [
      { value: "LF", label: "LF" },
      { value: "CRLF", label: "CR LF" },
    ],
  },
  {
    key: "bytes_copy",
    group: "Files",
    label: "Largest file the byte view inserts into",
    kind: "int",
    min: 1,
    max: 4096,
    unit: "GiB",
  },
  {
    key: "protobuf_descriptors",
    group: "Files",
    label: "Protobuf descriptors (.desc paths, split by ;)",
    kind: "str",
  },
  {
    key: "byteswidth",
    group: "Bytes",
    label: "Bytes a row",
    kind: "choice",
    choices: [
      { value: "8", label: "8" },
      { value: "16", label: "16" },
      { value: "24", label: "24" },
      { value: "32", label: "32" },
      { value: "fit", label: "Fit" },
    ],
  },
  {
    key: "bytesgroup",
    group: "Bytes",
    label: "Group",
    kind: "choice",
    choices: ["1", "2", "4", "8"].map((v) => ({ value: v, label: v })),
  },
  {
    key: "bytesoffset",
    group: "Bytes",
    label: "Offset",
    kind: "choice",
    choices: [
      { value: "hex", label: "Hex" },
      { value: "decimal", label: "Decimal" },
    ],
  },
  {
    key: "bytestext",
    group: "Bytes",
    label: "Side column",
    kind: "choice",
    choices: [
      { value: "ascii", label: "ASCII" },
      { value: "latin1", label: "Latin-1" },
      { value: "utf8", label: "UTF-8" },
      { value: "utf16le", label: "UTF-16 LE" },
      { value: "utf16be", label: "UTF-16 BE" },
    ],
  },
  bool("Bytes", "bytesupper", "Upper case hex"),
  bool("Bytes", "bytescolours", "Colour bytes by kind"),
];

/**
 * What a row's control gives, as the value saved: whole numbers kept to their range,
 * a choice saved as a number when it is one (`byteswidth = 16`, but `"fit"`), and null
 * for what can't be saved (a word where a number goes, a leader of two characters).
 */
export function valueFor(
  row: EditorSettingRow,
  text: string,
): SettingValue | null {
  switch (row.kind) {
    case "bool":
      return { kind: "bool", value: text === "true" };
    case "int": {
      const n = Number(text.trim());
      if (text.trim() === "" || !Number.isFinite(n)) return null;
      return {
        kind: "int",
        value: Math.min(row.max, Math.max(row.min, Math.round(n))),
      };
    }
    case "str": {
      if (!row.isOneChar) return { kind: "str", value: text };
      const chars = [...text.trim()];
      return chars.length === 1 ? { kind: "str", value: chars[0] ?? "" } : null;
    }
    case "choice":
      return /^\d+$/.test(text)
        ? { kind: "int", value: Number(text) }
        : { kind: "str", value: text };
  }
}
