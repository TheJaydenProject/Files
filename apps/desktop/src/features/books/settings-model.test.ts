import { describe, expect, test } from "bun:test";
import {
  BOOK_SETTINGS,
  type BookValues,
  bookCss,
  clampSetting,
  committedNumber,
  defaultBookValues,
  liveNumber,
  measurePx,
  PendingSettings,
} from "./settings-model";

describe("the books reading settings", () => {
  test("catalogue_matches_part_ii", () => {
    // Part II's catalog, in its order: 24 keys (text and page colour share a row).
    expect(BOOK_SETTINGS.map((s) => s.name)).toEqual([
      "books.font",
      "books.mono",
      "books.size",
      "books.weight",
      "books.min_size",
      "books.line_height",
      "books.paragraph",
      "books.indent",
      "books.word_spacing",
      "books.letter_spacing",
      "books.margin",
      "books.gap",
      "books.measure",
      "books.align",
      "books.hyphenate",
      "books.chapter_title",
      "books.page_progress",
      "books.progress_line",
      "books.theme",
      "books.text_color",
      "books.page_color",
      "books.book_colors",
      "books.invert_pictures",
      "books.styles",
    ]);
    const group = (g: string) =>
      BOOK_SETTINGS.filter((s) => s.group === g).map((s) => s.name.slice(6));
    expect(group("font")).toEqual([
      "font",
      "mono",
      "size",
      "weight",
      "min_size",
    ]);
    expect(group("spacing")).toEqual([
      "line_height",
      "paragraph",
      "indent",
      "word_spacing",
      "letter_spacing",
    ]);
    expect(group("layout")).toEqual([
      "margin",
      "gap",
      "measure",
      "align",
      "hyphenate",
    ]);
    expect(group("marks")).toEqual([
      "chapter_title",
      "page_progress",
      "progress_line",
    ]);
    expect(group("colours")).toEqual([
      "theme",
      "text_color",
      "page_color",
      "book_colors",
      "invert_pictures",
    ]);
    expect(group("styles")).toEqual(["styles"]);
    // Ranges and steps as Part II gives them.
    const range = (name: string) => {
      const control = BOOK_SETTINGS.find((s) => s.name === name)?.control;
      return control?.kind === "number"
        ? [control.least, control.most, control.step]
        : null;
    };
    expect(range("books.size")).toEqual([50, 300, 10]);
    expect(range("books.weight")).toEqual([100, 900, 100]);
    expect(range("books.min_size")).toEqual([0, 30, 1]);
    expect(range("books.line_height")).toEqual([1, 3, 0.1]);
    expect(range("books.paragraph")).toEqual([0, 3, 0.1]);
    expect(range("books.indent")).toEqual([0, 4, 0.5]);
    expect(range("books.word_spacing")).toEqual([-0.1, 1, 0.05]);
    expect(range("books.letter_spacing")).toEqual([-0.1, 0.3, 0.01]);
    expect(range("books.margin")).toEqual([0, 200, 4]);
    expect(range("books.gap")).toEqual([0, 30, 1]);
    expect(range("books.measure")).toEqual([20, 200, 1]);
    // The defaults Part II names; min_size's "None" is its least.
    const start = defaultBookValues();
    expect([start.size, start.weight, start.paragraph, start.indent]).toEqual([
      100, 400, 1, 1.5,
    ]);
    expect(start.min_size).toBe(0);
    const choices = (name: string) => {
      const control = BOOK_SETTINGS.find((s) => s.name === name)?.control;
      return control?.kind === "choice"
        ? control.options.map((o) => o.label)
        : null;
    };
    expect(choices("books.font")).toEqual(["Book's", "Serif", "Sans-serif"]);
    expect(choices("books.mono")).toEqual(["Book's", "Cascadia Mono"]);
    expect(choices("books.align")).toEqual(["The book's", "Justified", "Left"]);
    expect(choices("books.theme")).toEqual([
      "As Files",
      "Light",
      "Sepia",
      "Dark",
      "Your own",
    ]);
    expect(choices("books.book_colors")).toEqual([
      "Keep",
      "Fit to the page",
      "Replace",
    ]);
    expect(choices("books.styles")).toEqual([
      "Keep the book's",
      "Override with these",
    ]);
  });

  test("clamps_to_range_and_step", () => {
    expect(clampSetting("books.size", 305)).toBe(300);
    expect(clampSetting("books.size", 57)).toBe(60);
    expect(clampSetting("books.size", 10)).toBe(50);
    expect(clampSetting("books.line_height", 1.234)).toBe(1.2);
    expect(clampSetting("books.letter_spacing", -1)).toBe(-0.1);
    expect(clampSetting("books.word_spacing", 0.33)).toBe(0.35);
    expect(clampSetting("books.size", "big")).toBe(100);
    // A choice or colour that isn't one is the default; a switch takes only yes or no.
    expect(clampSetting("books.align", "centre")).toBe("book");
    expect(clampSetting("books.align", "justify")).toBe("justify");
    expect(clampSetting("books.text_color", "red")).toBe("#1b1b1b");
    expect(clampSetting("books.text_color", "#A0B1C2")).toBe("#a0b1c2");
    expect(clampSetting("books.hyphenate", "yes")).toBe(true);
    expect(clampSetting("books.hyphenate", false)).toBe(false);
  });

  test("the pages' styles follow the settings", () => {
    const values: BookValues = {
      ...defaultBookValues(),
      size: 120,
      line_height: 1.6,
      align: "justify",
      font: "serif",
      theme: "sepia",
      invert_pictures: true,
      min_size: 12,
    };
    const [before, after] = bookCss(values);
    // The book's own styles win over these unless asked to be overridden.
    expect(before).toContain("font-size: 120%");
    expect(before).toContain("line-height: 1.6");
    expect(before).toContain("text-align: justify");
    expect(before).toContain("font-family: serif");
    expect(after).toContain("background: #f4ecd8");
    expect(after).toContain("filter: invert(1) hue-rotate(180deg)");
    expect(after).toContain("font-size: max(12px");
    const overridden = bookCss({ ...values, styles: "override" });
    expect(overridden[0]).toBe("");
    expect(overridden[1]).toContain("line-height: 1.6 !important");
    // As Files leaves the page's colours to the book and Files' own look.
    expect(bookCss(defaultBookValues())[1]).not.toContain("background:");
    // The line length in characters, as pixels at the text's size.
    expect(measurePx({ ...defaultBookValues(), measure: 60, size: 100 })).toBe(
      480,
    );
    expect(measurePx({ ...defaultBookValues(), measure: 60, size: 150 })).toBe(
      720,
    );
  });

  test("a number typed in a box applies once it's a whole value, not per keystroke", () => {
    // Typing 150 over 100: 1 and 15 wait (below 50), 150 applies.
    expect(["1", "15", "150"].map((t) => liveNumber("books.size", t))).toEqual([
      null,
      null,
      150,
    ]);
    // Arrows and the spinner give values on the step and in range: they apply at once.
    expect(liveNumber("books.size", "110")).toBe(110);
    // Off the step, out of range, half typed or empty: wait for Enter or leaving.
    for (const text of ["155", "310", "", "-", "1e"]) {
      expect(liveNumber("books.size", text), text).toBeNull();
    }
    // A negative spacing can be typed: "-" waits, "-0.05" applies.
    expect(liveNumber("books.word_spacing", "-")).toBeNull();
    expect(liveNumber("books.word_spacing", "-0.05")).toBe(-0.05);
    // Enter or leaving the box keeps what was typed, in range and on the step; an
    // empty or unreadable box keeps the value it had.
    expect(committedNumber("books.size", "305", 100)).toBe(300);
    expect(committedNumber("books.size", "152", 100)).toBe(150);
    expect(committedNumber("books.size", "", 120)).toBe(120);
    expect(committedNumber("books.size", "-", 120)).toBe(120);
  });

  test("changes made quickly are written once, the last value each", async () => {
    const writes: [string, unknown][] = [];
    const pending = new PendingSettings();
    // Dragging the colour picker, then a size.
    pending.set("books.text_color", "#111111");
    pending.set("books.text_color", "#222222");
    pending.set("books.size", 120);
    pending.set("books.text_color", "#333333");
    const refused = await pending.write(async (key, value) => {
      writes.push([key, value]);
      return null;
    });
    expect(refused).toBeNull();
    expect(writes).toEqual([
      ["books.text_color", "#333333"],
      ["books.size", 120],
    ]);
    // Nothing left to write.
    expect(await pending.write(async () => "no")).toBeNull();
  });

  test("a change config.toml refuses is said, not dropped silently", async () => {
    const pending = new PendingSettings();
    pending.set("books.theme", "sepia");
    pending.set("books.size", 130);
    const refused = await pending.write(async (key) =>
      key === "books.size" ? "config.toml has an error on line 3." : null,
    );
    expect(refused).toBe(
      "The reading settings weren't kept: config.toml has an error on line 3.",
    );
  });
});
