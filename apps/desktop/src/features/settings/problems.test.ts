import { expect, test } from "bun:test";
import { describeConflict, describeProblem } from "./problems";

const TITLES: Record<string, string> = {
  "app.exit": "Exit Files",
  "palette.open": "Command palette",
};

test("a conflict names both commands and both keys", () => {
  expect(
    describeConflict(
      {
        area: "main",
        keys: "Ctrl+K V",
        winner: "app.exit",
        winnerKeys: "Ctrl+K",
        loser: "palette.open",
      },
      (id) => TITLES[id] ?? id,
    ),
  ).toBe(
    '"Ctrl+K V" for Command palette is kept but not used: "Ctrl+K" runs Exit Files.',
  );
});

test("names the file, line and column", () => {
  expect(
    describeProblem({
      file: "C:\\Users\\u\\.files\\config.toml",
      line: 2,
      column: 9,
      message: "string values must be quoted",
    }),
  ).toBe("config.toml, line 2, column 9: string values must be quoted");
});

test("leaves out the position when there is none", () => {
  expect(
    describeProblem({
      file: "C:\\x\\config.toml",
      line: 0,
      column: 0,
      message: "couldn't read the file",
    }),
  ).toBe("config.toml: couldn't read the file");
});
