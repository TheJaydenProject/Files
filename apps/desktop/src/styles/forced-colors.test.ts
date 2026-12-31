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

/** A state a person must see: chosen, the cursor, focus, the current item, selected
 * text. */
const STATE =
  /aria-selected="true"|data-cursor="true"|:focus|aria-current|selection/i;

test("forced_colors_keeps_focus_and_selection_visible", () => {
  // Windows' High Contrast replaces backgrounds and drops box-shadows (forced colours):
  // a chosen row, the cursor or a focus ring drawn only that way vanishes, so each such
  // rule needs a forced-colours twin in its sheet (review focus 2).
  const missing: string[] = [];
  for (const sheet of stylesheets(SRC)) {
    const { forced, rest } = splitForced(readFileSync(sheet, "utf8"));
    const twins = new Set(rules(forced).flatMap((r) => r.selectors));
    for (const { selectors, body } of rules(rest)) {
      const paintsOnlyFill =
        /(^|[;\s])(background|box-shadow)\s*:/.test(body) &&
        !/(^|[;\s])(outline|border)(-[a-z]+)?\s*:/.test(body);
      if (!paintsOnlyFill) continue;
      for (const selector of selectors) {
        if (STATE.test(selector) && !twins.has(selector)) {
          missing.push(`${relative(SRC, sheet)}: ${selector}`);
        }
      }
    }
  }
  expect(missing).toEqual([]);
});
