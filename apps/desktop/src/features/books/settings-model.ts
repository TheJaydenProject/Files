// The books reading settings (DESIGN Part II "Books reading settings", `[books]`): the
// catalog the settings window shows, each value kept in its range and step, and the
// styles they give the book's pages.

/** The window's tabs that hold settings (Part II's groups). */
export type BookGroup =
  "font" | "spacing" | "layout" | "marks" | "colours" | "styles";

export type BookControl =
  | { kind: "choice"; options: readonly { value: string; label: string }[] }
  | {
      kind: "number";
      least: number;
      most: number;
      step: number;
      unit: string;
      /** What the least value is called, when it means "none". */
      none?: string;
    }
  | { kind: "switch" }
  | { kind: "colour" };

/** Every reading setting's value, by its key in `[books]`. */
export interface BookValues {
  font: string;
  mono: string;
  size: number;
  weight: number;
  min_size: number;
  line_height: number;
  paragraph: number;
  indent: number;
  word_spacing: number;
  letter_spacing: number;
  margin: number;
  gap: number;
  measure: number;
  align: string;
  hyphenate: boolean;
  chapter_title: boolean;
  page_progress: boolean;
  progress_line: boolean;
  theme: string;
  text_color: string;
  page_color: string;
  book_colors: string;
  invert_pictures: boolean;
  styles: string;
}

export type BookKey = keyof BookValues;

export interface BookSetting {
  name: `books.${BookKey}`;
  group: BookGroup;
  title: string;
  /** A line under the title, where Part II gives one. */
  says?: string;
  control: BookControl;
  start: string | number | boolean;
}

const choice = (...options: [string, string][]): BookControl => ({
  kind: "choice",
  options: options.map(([value, label]) => ({ value, label })),
});
const number = (
  least: number,
  most: number,
  step: number,
  unit: string,
  none?: string,
): BookControl =>
  none === undefined
    ? { kind: "number", least, most, step, unit }
    : { kind: "number", least, most, step, unit, none };
const SWITCH: BookControl = { kind: "switch" };
const COLOUR: BookControl = { kind: "colour" };

/**
 * Part II's catalog, in its order. It names 24 keys (text and page colour share a row);
 * where it gives no default, the one here is Files' own.
 */
export const BOOK_SETTINGS: readonly BookSetting[] = [
  {
    name: "books.font",
    group: "font",
    title: "Font",
    control: choice(
      ["book", "Book's"],
      ["serif", "Serif"],
      ["sans", "Sans-serif"],
    ),
    start: "book",
  },
  {
    name: "books.mono",
    group: "font",
    title: "Monospace font",
    control: choice(["book", "Book's"], ["cascadia", "Cascadia Mono"]),
    start: "book",
  },
  {
    name: "books.size",
    group: "font",
    title: "Text size",
    says: "Ctrl+- and Ctrl+= change it as you read.",
    control: number(50, 300, 10, "%"),
    start: 100,
  },
  {
    name: "books.weight",
    group: "font",
    title: "Weight",
    control: number(100, 900, 100, ""),
    start: 400,
  },
  {
    name: "books.min_size",
    group: "font",
    title: "Smallest text",
    says: "Raises footnotes and small print",
    control: number(0, 30, 1, "px", "None"),
    start: 0,
  },
  {
    name: "books.line_height",
    group: "spacing",
    title: "Line height",
    control: number(1, 3, 0.1, "×"),
    start: 1.5,
  },
  {
    name: "books.paragraph",
    group: "spacing",
    title: "Space between paragraphs",
    control: number(0, 3, 0.1, "em"),
    start: 1,
  },
  {
    name: "books.indent",
    group: "spacing",
    title: "First-line indent",
    control: number(0, 4, 0.5, "em"),
    start: 1.5,
  },
  {
    name: "books.word_spacing",
    group: "spacing",
    title: "Word spacing",
    control: number(-0.1, 1, 0.05, "em"),
    start: 0,
  },
  {
    name: "books.letter_spacing",
    group: "spacing",
    title: "Letter spacing",
    control: number(-0.1, 0.3, 0.01, "em"),
    start: 0,
  },
  {
    name: "books.margin",
    group: "layout",
    title: "Top and bottom margins",
    control: number(0, 200, 4, "px"),
    start: 48,
  },
  {
    name: "books.gap",
    group: "layout",
    title: "Side margins",
    says: "Of the page's width",
    control: number(0, 30, 1, "%"),
    start: 6,
  },
  {
    name: "books.measure",
    group: "layout",
    title: "Line length",
    says: "In characters",
    control: number(20, 200, 1, "characters"),
    start: 72,
  },
  {
    name: "books.align",
    group: "layout",
    title: "Alignment",
    control: choice(
      ["book", "The book's"],
      ["justify", "Justified"],
      ["left", "Left"],
    ),
    start: "book",
  },
  {
    name: "books.hyphenate",
    group: "layout",
    title: "Hyphenate",
    control: SWITCH,
    start: true,
  },
  {
    name: "books.chapter_title",
    group: "marks",
    title: "Chapter title above",
    control: SWITCH,
    start: true,
  },
  {
    name: "books.page_progress",
    group: "marks",
    title: "Page progress",
    says: "Page in chapter, pages left, book progress",
    control: SWITCH,
    start: true,
  },
  {
    name: "books.progress_line",
    group: "marks",
    title: "Progress line",
    says: "Click or drag to go there",
    control: SWITCH,
    start: true,
  },
  {
    name: "books.theme",
    group: "colours",
    title: "Theme",
    control: choice(
      ["files", "As Files"],
      ["light", "Light"],
      ["sepia", "Sepia"],
      ["dark", "Dark"],
      ["custom", "Your own"],
    ),
    start: "files",
  },
  {
    name: "books.text_color",
    group: "colours",
    title: "Text colour",
    control: COLOUR,
    start: "#1b1b1b",
  },
  {
    name: "books.page_color",
    group: "colours",
    title: "Page colour",
    control: COLOUR,
    start: "#fdfcf8",
  },
  {
    name: "books.book_colors",
    group: "colours",
    title: "The book's colours",
    control: choice(
      ["keep", "Keep"],
      ["fit", "Fit to the page"],
      ["replace", "Replace"],
    ),
    start: "keep",
  },
  {
    name: "books.invert_pictures",
    group: "colours",
    title: "Invert pictures",
    control: SWITCH,
    start: false,
  },
  {
    name: "books.styles",
    group: "styles",
    title: "The book's styles",
    control: choice(
      ["keep", "Keep the book's"],
      ["override", "Override with these"],
    ),
    start: "keep",
  },
];

const BY_NAME = new Map<string, BookSetting>(
  BOOK_SETTINGS.map((s) => [s.name, s]),
);

/** Decimals in a step, so a value on it prints without float dust. */
function decimals(step: number): number {
  const text = String(step);
  const dot = text.indexOf(".");
  return dot < 0 ? 0 : text.length - dot - 1;
}

/**
 * `value` as setting `name` may hold it: a number on its step and in its range, one of
 * its choices, a colour as `#rrggbb`, a switch's yes or no; anything else, the default.
 */
export function clampSetting(
  name: string,
  value: unknown,
): string | number | boolean {
  const setting = BY_NAME.get(name);
  if (setting === undefined) return typeof value === "boolean" ? value : 0;
  const { control, start } = setting;
  switch (control.kind) {
    case "number": {
      if (typeof value !== "number" || !Number.isFinite(value)) return start;
      const { least, most, step } = control;
      const stepped = Math.round((value - least) / step) * step + least;
      const kept = Math.min(most, Math.max(least, stepped));
      return Number(kept.toFixed(decimals(step)));
    }
    case "choice":
      return control.options.some((o) => o.value === value)
        ? (value as string)
        : start;
    case "switch":
      return typeof value === "boolean" ? value : start;
    case "colour":
      return typeof value === "string" && /^#[0-9a-f]{6}$/i.test(value)
        ? value.toLowerCase()
        : start;
  }
}

/**
 * A number typed in a setting's box, once it's a whole value to show at once: in range
 * and on the step, as the arrows and the spinner give it; null while it's half typed
 * (final review B-I4: typing 150 over 100 went 50, 300, 300).
 */
export function liveNumber(name: string, text: string): number | null {
  const trimmed = text.trim();
  if (trimmed === "") return null;
  const value = Number(trimmed);
  if (!Number.isFinite(value)) return null;
  return clampSetting(name, value) === value ? value : null;
}

/**
 * What a setting's box keeps on Enter or on leaving it: the number typed, in range and
 * on the step; an empty or unreadable box keeps `current`.
 */
export function committedNumber(
  name: string,
  text: string,
  current: number,
): number {
  const value = Number(text.trim());
  if (text.trim() === "" || !Number.isFinite(value)) return current;
  return Number(clampSetting(name, value));
}

/**
 * Reading-setting changes waiting to be written: a colour picker dragged, or a size
 * stepped, is written once, its last value (final review B-12).
 */
export class PendingSettings {
  readonly #values = new Map<string, string | number | boolean>();

  set(key: string, value: string | number | boolean): void {
    this.#values.set(key, value);
  }

  /**
   * Writes what's waiting through `write`, each key once; says the first refusal (a
   * broken config.toml keeps nothing), or null when all were kept.
   */
  async write(
    write: (
      key: string,
      value: string | number | boolean,
    ) => Promise<string | null>,
  ): Promise<string | null> {
    const waiting = [...this.#values];
    this.#values.clear();
    let refused: string | null = null;
    for (const [key, value] of waiting) {
      const why = await write(key, value);
      refused ??= why;
    }
    return refused === null
      ? null
      : `The reading settings weren't kept: ${refused}`;
  }
}

/** Every setting at its default. */
export function defaultBookValues(): BookValues {
  return valuesOf({});
}

/** The settings from `[books]` as config.toml has them, each kept in its range. */
export function valuesOf(books: Partial<Record<string, unknown>>): BookValues {
  const out: Record<string, unknown> = {};
  for (const setting of BOOK_SETTINGS) {
    const key = setting.name.slice("books.".length);
    out[key] = clampSetting(setting.name, books[key]);
  }
  return out as unknown as BookValues;
}

/** A theme's text and page colours; null for "As Files" (the book's own). */
function themeColours(values: BookValues): [string, string] | null {
  switch (values.theme) {
    case "light":
      return ["#1b1b1b", "#ffffff"];
    case "sepia":
      return ["#5b4636", "#f4ecd8"];
    case "dark":
      return ["#dddddd", "#1e1e1e"];
    case "custom":
      return [values.text_color, values.page_color];
    default:
      return null;
  }
}

/**
 * The line length in pixels at the text's size: a character is about half the text's
 * height, 8 px at 100 %.
 */
// SIMPLIFICATION: one width per character for every font; a narrow or wide face makes
// lines a little shorter or longer than asked. Upgrade: measure the book's font.
export function measurePx(values: BookValues): number {
  return Math.round((values.measure * 8 * values.size) / 100);
}

/**
 * The pages' styles as foliate-js takes them: what goes before the book's own (which
 * then wins) and what goes after (which wins over it). Text size and colours always win;
 * the typography wins only with "Override with these".
 */
export function bookCss(values: BookValues): [string, string] {
  const override = values.styles === "override";
  const mark = override ? " !important" : "";
  const body: string[] = [`font-weight: ${values.weight}${mark};`];
  if (values.font === "serif") body.push(`font-family: serif${mark};`);
  if (values.font === "sans") body.push(`font-family: sans-serif${mark};`);
  const text: string[] = [
    `line-height: ${values.line_height}${mark};`,
    `text-indent: ${values.indent}em${mark};`,
    `margin-block: 0 ${values.paragraph}em${mark};`,
    `word-spacing: ${values.word_spacing}em${mark};`,
    `letter-spacing: ${values.letter_spacing}em${mark};`,
    `hyphens: ${values.hyphenate ? "auto" : "manual"}${mark};`,
  ];
  if (values.align === "justify") text.push(`text-align: justify${mark};`);
  if (values.align === "left") text.push(`text-align: start${mark};`);
  const typography = [
    `html { font-size: ${values.size}% !important; }`,
    `body { ${body.join(" ")} }`,
    `p, li, blockquote, dd { ${text.join(" ")} }`,
    ...(values.mono === "cascadia"
      ? [
          `pre, code, kbd, samp, tt { font-family: "Cascadia Mono", Consolas, monospace${mark}; }`,
        ]
      : []),
  ].join("\n");
  const after: string[] = [];
  const colours = themeColours(values);
  if (colours !== null) {
    const [ink, page] = colours;
    after.push(
      `html, body { color: ${ink} !important; background: ${page} !important; }`,
    );
    if (values.book_colors !== "keep") {
      after.push(
        "body *:not(img):not(svg):not(video) { background-color: transparent !important; }",
      );
    }
    if (values.book_colors === "replace") {
      after.push("body * { color: inherit !important; }");
    }
  }
  if (values.invert_pictures) {
    after.push(
      "img, svg, image, video { filter: invert(1) hue-rotate(180deg); }",
    );
  }
  if (values.min_size > 0) {
    // SIMPLIFICATION: small print is found by its usual elements and classes, not by
    // its computed size, which CSS can't read.
    after.push(
      `:is(small, sub, sup, aside, figcaption, .footnote, .note) { font-size: max(${values.min_size}px, 0.83em) !important; }`,
    );
  }
  return override
    ? ["", [typography, ...after].join("\n")]
    : [typography, after.join("\n")];
}
