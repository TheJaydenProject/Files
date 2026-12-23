import { expect, test } from "bun:test";
import { describeProblem } from "./problems";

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
