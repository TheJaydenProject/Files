// Accessibility (DESIGN B-12, NFR-14): axe-core reads what each screen renders, against
// WCAG 2.2 A and AA. Colour contrast needs a laid-out page, which jsdom has none of:
// scripts/check-contrast.py checks the colour tokens, and the in-app check runs axe in
// the app itself.
import { expect, test } from "bun:test";
import axe from "axe-core";
import { JSDOM } from "jsdom";
import type { ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { COLUMNS, type Config_Serialize, type Row_Serialize } from "./bindings";
import { ExitAskFace } from "./features/capture/exit-ask-dialog";
import { TrimDialog } from "./features/capture/trim-dialog";
import { ConsentQuestion } from "./features/link/consent-dialog";
import { ConfirmQuestion } from "./features/ops/confirm-dialog";
import { NewFileDialog } from "./features/ops/new-file-dialog";
import { Palette } from "./features/palette/palette";
import { Breadcrumbs } from "./features/panes/breadcrumbs";
import { VirtualList } from "./features/panes/virtual-list";
import { GoToDialog } from "./features/places/goto-dialog";
import { KeySheet } from "./features/settings/key-sheet";
import { CapturesSection } from "./features/settings/sections/captures-section";
import { LinkSection } from "./features/settings/sections/link-section";

/** What WCAG 2.2 A and AA ask, as axe sorts its rules. */
const WCAG = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];

/** axe's serious and critical findings on what `screen` renders, as "rule: where". */
async function seriousProblems(screen: () => ReactElement): Promise<string[]> {
  const dom = new JSDOM(
    `<!doctype html><html lang="en"><head><title>Files</title></head><body><main></main></body></html>`,
    { runScripts: "outside-only", pretendToBeVisual: true },
  );
  // Rendered with this page as the window, for the screens that read it as they render;
  // bun has no window, and other test files look for one, so it goes again after.
  const global = globalThis as { window?: unknown };
  const hadWindow = "window" in globalThis;
  const before = global.window;
  global.window = dom.window;
  let html: string;
  try {
    html = renderToStaticMarkup(screen());
  } finally {
    if (hadWindow) global.window = before;
    else delete global.window;
  }
  const main = dom.window.document.querySelector("main");
  if (main !== null) main.innerHTML = html;
  // Dialogs open with showModal as they mount; open here, so axe reads them.
  for (const dialog of dom.window.document.querySelectorAll("dialog")) {
    dialog.setAttribute("open", "");
  }
  dom.window.eval(axe.source);
  const scanner = (dom.window as unknown as { axe: typeof axe }).axe;
  const { violations } = await scanner.run(dom.window.document, {
    runOnly: { type: "tag", values: WCAG },
    rules: { "color-contrast": { enabled: false } },
  });
  return violations
    .filter((v) => v.impact === "serious" || v.impact === "critical")
    .map(
      (v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`,
    );
}

const noop = () => {};

function row(id: number, name: string, isDir: boolean): Row_Serialize {
  return {
    id,
    name,
    isDir,
    size: isDir ? null : 2048,
    modifiedMs: 1_798_718_400_000,
    attributes: isDir ? 16 : 32,
    typeName: isDir ? "File folder" : "Text Document",
    drive: null,
    selected: name === "notes.txt",
    values: [],
    group: null,
    git: null,
    folder: null,
  };
}

const ROWS = [
  row(1, "Projects", true),
  row(2, "notes.txt", false),
  row(3, "plan.md", false),
];

const DETAILS = COLUMNS.filter((c) =>
  ["size", "type", "modified"].includes(c.id),
);

const SCREENS: [string, () => ReactElement][] = [
  [
    "the file list (a grid of rows)",
    () => (
      <VirtualList
        rows={ROWS.length}
        cursor={1}
        generation={1}
        rowAt={(i) => ROWS[i]}
        isFresh={() => true}
        fetchRows={noop}
        isFollowing={false}
        onPick={noop}
        onDragOut={noop}
        onOpen={noop}
        onPageRows={noop}
        sort={{ field: "name", descending: false, foldersFirst: true }}
        folder={String.raw`C:\Users\me\Documents`}
        columns={DETAILS}
        widths={{}}
        onSort={noop}
        onHeaderMenu={noop}
        onPaneMenu={noop}
        onRowMenu={noop}
        zoom={100}
        rowHeight={24}
        iconCss={16}
        thumbs={null}
        renaming={null}
        onRenameDone={noop}
      />
    ),
  ],
  [
    "the breadcrumbs",
    () => (
      <Breadcrumbs
        address={String.raw`C:\Users\me\Documents`}
        onGo={noop}
        onMenu={noop}
        onEdit={noop}
      />
    ),
  ],
  [
    "the command palette",
    () => (
      <Palette
        items={[
          { id: "ops.copy", title: "Copy to other pane", keys: "F5" },
          {
            id: "ops.undo",
            title: "Undo",
            keys: "Ctrl+Z",
            isEnabled: false,
            why: "Nothing to undo",
          },
        ]}
        recent={[]}
        onRun={noop}
        onGo={noop}
        onClose={noop}
      />
    ),
  ],
  [
    "the key sheet (F1)",
    () => (
      <KeySheet
        rows={[
          { id: "ops.copy", title: "Copy to other pane", keys: ["F5"] },
          {
            id: "app.palette",
            title: "Command palette",
            keys: ["Ctrl+Shift+P"],
          },
        ]}
        onChangeKeys={noop}
        onClose={noop}
      />
    ),
  ],
  [
    "a question (ops.confirm)",
    () => (
      <ConfirmQuestion
        question={{
          message: "Delete 2 items?",
          detail: "notes.txt and plan.md go to the Recycle Bin.",
          confirm: "Delete",
        }}
      />
    ),
  ],
  [
    "exit.ask while the recording stops",
    () => (
      <ExitAskFace
        failure={null}
        isStopping={true}
        firstRef={{ current: null }}
        onStop={noop}
        onCancel={noop}
      />
    ),
  ],
  [
    "exit.ask when the recording didn't stop",
    () => (
      <ExitAskFace
        failure="The recording didn't stop in time, so Files stayed open to keep it."
        isStopping={false}
        firstRef={{ current: null }}
        onStop={noop}
        onCancel={noop}
      />
    ),
  ],
  [
    "Link's consent question",
    () => (
      <ConsentQuestion
        question={{
          id: 3,
          name: "laptop",
          fingerprint: "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567",
        }}
        onAnswer={noop}
      />
    ),
  ],
  [
    "Go to folder",
    () => (
      <GoToDialog
        folder={String.raw`C:\Users\me`}
        title="Go to folder"
        onGo={noop}
        onClose={noop}
      />
    ),
  ],
  ["New file", () => <NewFileDialog onClose={noop} />],
  [
    "the trim dialog",
    () => (
      <TrimDialog
        ask={{
          path: String.raw`C:\Captures\2026-12\clip.mp4`,
          info: {
            name: "clip.mp4",
            width: 320,
            height: 240,
            fps: 10,
            durationMs: 4_033,
            keyframesMs: [0, 1_000, 2_000, 3_000],
            filmstrip: [
              { tsMs: 0, picture: "data:," },
              { tsMs: 1_000, picture: "data:," },
            ],
          },
        }}
        onClose={noop}
      />
    ),
  ],
  [
    "Settings, Captures",
    () => (
      <CapturesSection
        config={
          {
            captures: {
              keys: true,
              at_login: false,
              snip: false,
              copy_recordings: false,
              gif_fps: 15,
              gif_offer_mb: 8,
              max_fps: 60,
              follow_window: true,
              size: "1280x720",
              audio_two_tracks: false,
              keep_awake: 0,
              folder: "",
              ffmpeg: "",
            },
          } as unknown as Config_Serialize
        }
        isShown={() => true}
        save={noop}
        saveError={null}
        saveFolder={async () => null}
      />
    ),
  ],
  [
    "Settings, Link",
    () => (
      <LinkSection
        config={
          {
            link: {
              serve: false,
              relay: "",
              take_over: false,
              second: false,
              mark: false,
            },
            blank: { while_viewing: true, ignore_input: false },
            awake: { hours: 0, with_server: false },
          } as unknown as Config_Serialize
        }
        isShown={() => true}
        save={noop}
        saveError={null}
        identity={{
          fingerprint: "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567",
          id: "abcdefghijklmnop",
          keyPath: String.raw`C:\Users\me\.files\link.key`,
        }}
        identityProblem={null}
        peers={[]}
        onForget={noop}
      />
    ),
  ],
];

for (const [name, screen] of SCREENS) {
  test(`${name}: no serious or critical accessibility problem`, async () => {
    expect(await seriousProblems(screen)).toEqual([]);
  });
}

test("the scan finds a problem when there is one", async () => {
  // A button with no name, which a screen reader can only call "button".
  const problems = await seriousProblems(() => (
    <button type="button">
      <svg aria-hidden="true" />
    </button>
  ));
  expect(problems.some((p) => p.startsWith("button-name"))).toBe(true);
});
