import { expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";

const SRC = join(import.meta.dir, "..");

/** Every stylesheet of the app. */
function stylesheets(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) return stylesheets(path);
    return entry.name.endsWith(".css") ? [path] : [];
  });
}

/** The `@media (forced-colors: active)` blocks' inside, and the rest of the sheet. */
function splitForced(css: string): { forced: string; rest: string } {
  const text = css.replace(/\/\*[\s\S]*?\*\//g, "");
  let forced = "";
  let rest = "";
  let at = 0;
  for (;;) {
    const start = text.indexOf("@media (forced-colors: active)", at);
    if (start < 0) break;
    const open = text.indexOf("{", start);
    let depth = 1;
    let end = open + 1;
    while (depth > 0 && end < text.length) {
      if (text[end] === "{") depth++;
      if (text[end] === "}") depth--;
      end++;
    }
    rest += text.slice(at, start);
    forced += text.slice(open + 1, end - 1);
    at = end;
  }
  rest += text.slice(at);
  return { forced, rest };
}

/** Each rule's selectors (one by one, spaces tidied) and its declarations. */
function rules(css: string): { selectors: string[]; body: string }[] {
  return [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map((m) => ({
    selectors: (m[1] ?? "")
      .split(",")
      .map((s) => s.replace(/\s+/g, " ").trim())
      .filter((s) => s !== "" && !s.startsWith("@")),
    body: m[2] ?? "",
  }));
}

/** A state a person must see: chosen, the cursor, focus, the current or active item, a
 * pressed or checked toggle, selected text or bytes. */
const STATE =
  /aria-selected="true"|data-selected="true"|data-cursor="true"|data-active="true"|aria-pressed="true"|aria-checked="true"|:focus|aria-current|selection/i;

/** What says something by its fill alone without being a state: git's badges. */
const BADGE = /^\.git-mark$/;

/** Declarations seen only as colour, which forced colours replace or drop. */
const COLOUR_ONLY =
  /(^|[;\s])(background(-color)?|box-shadow|color|border-color|outline-color)\s*:/;

/** Whether `body` draws an outline or a border: not none, 0, hidden or transparent. */
function drawsLine(body: string): boolean {
  const lines = body.matchAll(
    /(?:^|[;\s])(?:outline|border)(?:-(?:top|right|bottom|left|inline|block)(?:-(?:start|end))?)?(?:-(?:width|style))?\s*:\s*([^;]+)/g,
  );
  for (const [, value = ""] of lines) {
    const v = value.trim();
    if (/^0(px)?$/.test(v) || /\b(none|hidden|transparent)\b/i.test(v))
      continue;
    return true;
  }
  return false;
}

test("forced_colors_keeps_focus_and_selection_visible", () => {
  // Windows' High Contrast replaces colours and drops backgrounds and box-shadows (forced
  // colours): a chosen row, the cursor, a focus ring, a pressed toggle or a badge shown
  // only that way vanishes, so each such rule needs a forced-colours twin in its sheet
  // (review focus 2, review B-3).
  const missing: string[] = [];
  for (const sheet of stylesheets(SRC)) {
    const { forced, rest } = splitForced(readFileSync(sheet, "utf8"));
    const twins = new Set(rules(forced).flatMap((r) => r.selectors));
    for (const { selectors, body } of rules(rest)) {
      if (!COLOUR_ONLY.test(body) || drawsLine(body)) continue;
      for (const selector of selectors) {
        // A state inside :not(...) is its absence: an untracked name not chosen.
        const shown = selector.replace(/:not\([^()]*\)/g, "");
        const needsTwin = STATE.test(shown) || BADGE.test(selector);
        if (needsTwin && !twins.has(selector)) {
          missing.push(`${relative(SRC, sheet)}: ${selector}`);
        }
      }
    }
  }
  expect(missing).toEqual([]);
});

test("whatever sits on the system's highlight reads in HighlightText, typed text aside", () => {
  // Review B-2: forced-color-adjust is inherited, so a chosen row's keys, muted words
  // and marks kept their own colours on the highlight (1.46:1 for a palette key on a
  // light Highlight). Text inputs inside stay the system's (F2's rename box).
  const missing: string[] = [];
  for (const sheet of stylesheets(SRC)) {
    const forced = rules(splitForced(readFileSync(sheet, "utf8")).forced);
    const twins = new Map(
      forced.flatMap((r) => r.selectors.map((s) => [s, r.body])),
    );
    for (const { selectors, body } of forced) {
      const ownsHighlight =
        /forced-color-adjust\s*:\s*none/.test(body) &&
        /(^|[;\s])background\s*:\s*Highlight\b/.test(body) &&
        /(^|[;\s])color\s*:\s*HighlightText\b/.test(body);
      if (!ownsHighlight) continue;
      for (const selector of selectors) {
        const inside = twins.get(`${selector} *:not(input)`);
        if (
          inside === undefined ||
          !/color\s*:\s*HighlightText\b/.test(inside)
        ) {
          missing.push(`${relative(SRC, sheet)}: ${selector} *:not(input)`);
        }
      }
    }
  }
  expect(missing).toEqual([]);
  // F2's box, inside a chosen row, takes the system's field colours.
  const pane = rules(
    splitForced(readFileSync(join(SRC, "features/panes/pane.css"), "utf8"))
      .forced,
  );
  expect(
    pane.some(
      (r) =>
        r.selectors.includes(".pane-rename-input") &&
        /forced-color-adjust\s*:\s*auto/.test(r.body),
    ),
  ).toBe(true);
});
