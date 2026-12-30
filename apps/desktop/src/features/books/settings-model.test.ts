import { describe, expect, test } from "bun:test";
import {
  BOOK_SETTINGS,
  type BookValues,
  bookCss,
  clampSetting,
  defaultBookValues,
  measurePx,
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
});
