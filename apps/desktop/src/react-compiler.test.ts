// Runs the React Compiler over every component and hook (final review I-3, I-4). A
// function it skips silently loses its memoisation, and an impure call during render,
// such as Date.now(), is cached once and never runs again. Either fails this test.
import { expect, test } from "bun:test";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { transformSync } from "@babel/core";
import reactCompiler from "babel-plugin-react-compiler";

const SRC = import.meta.dir;
const PROBLEMS = new Set([
  "CompileError",
  "CompileDiagnostic",
  "CompileSkip",
  "PipelineError",
]);

interface CompilerEvent {
  kind: string;
  fnName?: string | null;
  reason?: string;
  detail?: {
    reason?: string;
    description?: string | null;
    options?: { reason?: string; description?: string | null };
  };
}

function sourceFiles(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) return sourceFiles(path);
    const isSource =
      /\.tsx?$/.test(name) &&
      !name.endsWith(".test.ts") &&
      name !== "bindings.ts";
    return isSource ? [path] : [];
  });
}

function describeEvent(e: CompilerEvent): string {
  const d = e.detail ?? {};
  return [
    d.reason ?? d.options?.reason ?? e.reason,
    d.description ?? d.options?.description,
  ]
    .filter(Boolean)
    .join(" ");
}

/** Every file in one test takes seconds, more with each component and much longer
 * beside a build: bun's 5 s default would fail it for being slow, not for what it
 * finds. */
const COMPILE_ALL_MS = 60_000;

test(
  "the React Compiler compiles every component and hook",
  () => {
    const problems: string[] = [];
    for (const file of sourceFiles(SRC)) {
      transformSync(readFileSync(file, "utf8"), {
        filename: file,
        babelrc: false,
        configFile: false,
        parserOpts: { plugins: ["typescript", "jsx"] },
        plugins: [
          [
            reactCompiler,
            {
              panicThreshold: "none",
              environment: { validateNoImpureFunctionsInRender: true },
              logger: {
                logEvent(_filename: string, event: CompilerEvent) {
                  if (!PROBLEMS.has(event.kind)) return;
                  problems.push(
                    `${relative(SRC, file)} ${event.fnName ?? ""}: ${event.kind} ${describeEvent(event)}`,
                  );
                },
              },
            },
          ],
        ],
      });
    }
    expect(problems).toEqual([]);
  },
  COMPILE_ALL_MS,
);
