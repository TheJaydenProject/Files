// Accessibility (DESIGN B-12, NFR-14): axe-core reads what each screen renders, against
// WCAG 2.2 A and AA. Colour contrast needs a laid-out page, which jsdom has none of:
// scripts/check-contrast.py checks the colour tokens, and the in-app check runs axe in
// the app itself.
import { expect, test } from "bun:test";
import axe from "axe-core";
import { JSDOM } from "jsdom";
import type { ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import {
  COLUMNS,
  type Config_Serialize,
  type EditorConfig_Serialize,
  type Row_Serialize,
} from "./bindings";
import { buildKeymap } from "./commands/keymap";
import { CompressDialog } from "./features/archive/compress-dialog";
import { ExtractToDialog } from "./features/archive/extract-to-dialog";
import { PasswordAsk } from "./features/archive/password-dialog";
import { BooksFolderDialog } from "./features/books/books-folder-dialog";
import { CapturesFolderDialog } from "./features/capture/captures-folder-dialog";
import { ExitAskFace } from "./features/capture/exit-ask-dialog";
import { FileAwayDialog } from "./features/capture/file-away-dialog";
import { GifDialog } from "./features/capture/gif-dialog";
import { TrimDialog } from "./features/capture/trim-dialog";
import { CompareDialog } from "./features/compare/compare-view";
import { DiagnosticsPage } from "./features/diagnostics/diagnostics-page";
import { EditorSettings } from "./features/editor/editor-settings";
import { FileFinder } from "./features/editor/finder";
import { WorkspaceDialog } from "./features/frame/workspace-dialog";
import type { WorkspaceDeps } from "./features/frame/workspaces";
import { DuplicatesDialog } from "./features/index/duplicates-dialog";
import { ConsentQuestion } from "./features/link/consent-dialog";
import { NotesList } from "./features/notifications/notes-view";
import { QuestionDialog } from "./features/ops/clash-dialog";
import { ConfirmQuestion } from "./features/ops/confirm-dialog";
import { FinishedJobsDialog } from "./features/ops/finished-jobs";
import { HeldDialog } from "./features/ops/held-dialog";
import { LinksDialog, MissingTargetDialog } from "./features/ops/links-dialog";
import { NameMapDialog } from "./features/ops/name-map-dialog";
import { NewFileDialog } from "./features/ops/new-file-dialog";
import { PartialsDialog } from "./features/ops/partials-dialog";
import { PropertiesDialog } from "./features/ops/properties-dialog";
import { TargetDialog } from "./features/ops/target-dialog";
import { Palette } from "./features/palette/palette";
import { Breadcrumbs } from "./features/panes/breadcrumbs";
import { VirtualList } from "./features/panes/virtual-list";
import { GoToDialog } from "./features/places/goto-dialog";
import { RecentDialog } from "./features/places/recent-dialog";
import { CacheDialog } from "./features/remote/cache-dialog";
import { ConnectDialog } from "./features/remote/connect-dialog";
import { ConnectionsView } from "./features/remote/connections-view";
import { KeyChangedDialog } from "./features/remote/key-changed-dialog";
import { QuestionAsk } from "./features/remote/question-dialog";
import { SmbDialog } from "./features/remote/smb-dialogs";
import { RenameDialog } from "./features/rename/rename-dialog";
import { SearchDialog } from "./features/search/search-dialog";
import { KeySheet } from "./features/settings/key-sheet";
import { CapturesSection } from "./features/settings/sections/captures-section";
import { LinkSection } from "./features/settings/sections/link-section";
import { SettingsWindow } from "./features/settings/settings-window";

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

/** Workspaces that are never asked for: the dialog only renders here. */
const workspaceDeps: WorkspaceDeps = {
  save: async () => null,
  open: async () => "none",
  remove: async () => null,
  currentLayout: () => null,
  restoreLayout: noop,
  notify: noop,
};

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
    // One OneDrive file, so its badge is scanned too (B-28).
    cloud: name === "notes.txt" ? "onThisPc" : null,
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
  // Review B-7: every dialog that renders from its props.
  [
    "the clash question (Narrator checklist 2)",
    () => (
      <QuestionDialog
        job={1}
        seq={4}
        question={{
          kind: "clash",
          source: {
            name: "notes.txt",
            isDir: false,
            size: 2048,
            modifiedMs: 1_798_718_400_000,
          },
          target: {
            name: "notes.txt",
            isDir: false,
            size: 1024,
            modifiedMs: 1_798_632_000_000,
          },
        }}
      />
    ),
  ],
  [
    "a failure during a copy",
    () => (
      <QuestionDialog
        job={1}
        seq={5}
        question={{
          kind: "failed",
          item: String.raw`C:\Windows\notes.txt`,
          error: {
            code: "access_denied",
            message: "Windows refused access.",
            retryable: true,
            adminWouldHelp: true,
          },
        }}
      />
    ),
  ],
  [
    "an archive too big to extract unasked",
    () => (
      <QuestionDialog
        job={1}
        seq={6}
        question={{
          kind: "bigUnpack",
          archive: String.raw`C:\Downloads\big.zip`,
          total: 30_000_000_000,
          ratio: 150,
        }}
      />
    ),
  ],
  [
    "names Windows can't take",
    () => (
      <NameMapDialog
        job={1}
        seq={7}
        question={{
          kind: "names",
          renames: [
            {
              item: "what?.txt",
              why: "? isn't allowed",
              lookAlike: "what？.txt",
              underscores: "what_.txt",
            },
          ],
          more: 0,
          moving: false,
        }}
      />
    ),
  ],
  [
    "links in a copy",
    () => (
      <LinksDialog
        job={1}
        seq={8}
        question={{ kind: "links", links: [String.raw`C:\work\link`], more: 0 }}
      />
    ),
  ],
  [
    "a folder that went away",
    () => (
      <MissingTargetDialog
        job={1}
        seq={9}
        question={{
          kind: "missingTarget",
          folder: String.raw`D:\Backup`,
          long: false,
        }}
      />
    ),
  ],
  [
    "Rename by rules",
    () => (
      <RenameDialog
        sources={[
          {
            path: String.raw`C:\work\a.txt`,
            name: "a.txt",
            isDir: false,
            modifiedMs: 1_798_718_400_000,
          },
        ]}
        onRun={async () => null}
        onClose={noop}
      />
    ),
  ],
  [
    "Search names",
    () => (
      <SearchDialog
        start={{
          folder: String.raw`C:\work`,
          text: "notes",
          matchCase: false,
          regex: false,
          everywhere: false,
          contents: false,
        }}
        onSearch={async () => null}
        onClose={noop}
      />
    ),
  ],
  ["Properties", () => <PropertiesDialog onClose={noop} />],
  [
    "Find duplicates",
    () => (
      <DuplicatesDialog
        folder={String.raw`C:\work`}
        onShow={noop}
        onClose={noop}
      />
    ),
  ],
  ["Connect", () => <ConnectDialog onClose={noop} />],
  [
    "Map a network drive",
    () => (
      <SmbDialog
        ask={{ kind: "map", place: String.raw`\\server\share` }}
        onClose={noop}
      />
    ),
  ],
  [
    "Sign in to a share",
    () => (
      <SmbDialog
        ask={{ kind: "signIn", place: String.raw`\\server\share` }}
        onClose={noop}
      />
    ),
  ],
  [
    "Disconnect a drive",
    () => (
      <SmbDialog
        ask={{
          kind: "disconnect",
          letter: "M:",
          question: "Files on M: are open. Disconnect anyway?",
        }}
        onClose={noop}
      />
    ),
  ],
  ["Connections", () => <ConnectionsView onClose={noop} />],
  ["Cache", () => <CacheDialog onClose={noop} />],
  [
    "a changed host key",
    () => (
      <KeyChangedDialog
        change={{
          address: "sftp://server",
          message: "The host key of server changed.",
          oldKey: "SHA256:old",
          newKey: "SHA256:new",
        }}
        onClose={noop}
      />
    ),
  ],
  [
    "Compress",
    () => (
      <CompressDialog
        ask={{
          items: { kind: "paths", paths: [String.raw`C:\work\a.txt`] },
          count: 1,
          name: "a",
          here: String.raw`C:\work`,
          other: String.raw`D:\backup`,
        }}
        onClose={noop}
      />
    ),
  ],
  [
    "Extract to",
    () => (
      <ExtractToDialog
        ask={{
          items: { kind: "paths", paths: [String.raw`C:\work\a.zip`] },
          count: 1,
          folder: String.raw`C:\work\a`,
        }}
        onClose={noop}
      />
    ),
  ],
  ["Copy to folder", () => <TargetDialog mode="copy" onClose={noop} />],
  ["Recent places", () => <RecentDialog onGo={noop} onClose={noop} />],
  ["Finished jobs", () => <FinishedJobsDialog onClose={noop} />],
  ["What is holding this?", () => <HeldDialog onClose={noop} />],
  [
    "partial copies left",
    () => (
      <PartialsDialog
        found={[
          { path: String.raw`C:\work\big.iso.files-partial`, size: 1024 },
        ]}
        onClose={noop}
      />
    ),
  ],
  [
    "Compare and sync",
    () => (
      <CompareDialog
        start={{
          left: String.raw`C:\work`,
          right: String.raw`D:\backup`,
          mode: "compare",
        }}
        onClose={noop}
      />
    ),
  ],
  [
    "Captures folder",
    () => (
      <CapturesFolderDialog
        ask={{ current: "", own: String.raw`C:\Users\me\Pictures\Captures` }}
        save={async () => null}
        onClose={noop}
      />
    ),
  ],
  ...(["save", "open", "delete"] as const).map(
    (mode): [string, () => ReactElement] => [
      `Workspace (${mode})`,
      () => (
        <WorkspaceDialog
          ask={{ mode, names: ["work", "photos"], unread: 0 }}
          deps={workspaceDeps}
          onClose={noop}
        />
      ),
    ],
  ),
  [
    "Workspace (none kept)",
    () => (
      <WorkspaceDialog
        ask={{ mode: "open", names: [], unread: 0 }}
        deps={workspaceDeps}
        onClose={noop}
      />
    ),
  ],
  [
    "Workspace (one unreadable)",
    () => (
      <WorkspaceDialog
        ask={{ mode: "delete", names: ["work"], unread: 1 }}
        deps={workspaceDeps}
        onClose={noop}
      />
    ),
  ],
  [
    "Rename and file away",
    () => (
      <FileAwayDialog
        ask={{
          items: { kind: "paths", paths: [String.raw`C:\Captures\shot.png`] },
          count: 1,
          folder: String.raw`C:\work`,
        }}
        onClose={noop}
      />
    ),
  ],
  [
    "Make a GIF",
    () => (
      <GifDialog
        ask={{
          path: String.raw`C:\Captures\clip.mp4`,
          info: {
            name: "clip.mp4",
            width: 320,
            height: 240,
            fps: 10,
            durationMs: 4_033,
            keyframesMs: [0],
            filmstrip: [],
          },
        }}
        fps={15}
        onClose={noop}
      />
    ),
  ],
  [
    "Books folder",
    () => (
      <BooksFolderDialog
        shown={String.raw`C:\Users\me\Books`}
        onDone={noop}
        onClose={noop}
      />
    ),
  ],
  [
    "Diagnostics",
    () => <DiagnosticsPage onClose={noop} onOpenLogFolder={noop} />,
  ],
  [
    "an archive's password",
    () => <PasswordAsk file={String.raw`C:\work\secret.zip`} wasWrong={true} />,
  ],
  [
    "a new host key",
    () => (
      <QuestionAsk
        ask={{
          id: 1,
          question: {
            kind: "hostKey",
            host: "server",
            port: 22,
            keyType: "ssh-ed25519",
            fingerprint: "SHA256:abc",
          },
        }}
      />
    ),
  ],
  [
    "an SSH password",
    () => (
      <QuestionAsk
        ask={{
          id: 2,
          question: {
            kind: "password",
            user: "me",
            host: "server",
            wrong: false,
          },
        }}
      />
    ),
  ],
  [
    "a server's own prompts",
    () => (
      <QuestionAsk
        ask={{
          id: 3,
          question: {
            kind: "prompts",
            host: "server",
            name: "Two-step sign-in",
            instructions: "Type the code from your phone.",
            prompts: [{ text: "Code:", echo: true }],
          },
        }}
      />
    ),
  ],
  ["the notifications", () => <NotesList onClose={noop} />],
  [
    "the editor's settings",
    () => (
      <EditorSettings
        config={{} as EditorConfig_Serialize}
        fileActions={null}
        onClose={noop}
      />
    ),
  ],
  [
    "the editor's file finder",
    () => (
      <FileFinder
        root={String.raw`C:\src`}
        hidden={false}
        onOpen={noop}
        onClose={noop}
      />
    ),
  ],
  [
    "Settings, as it opens",
    () => (
      <SettingsWindow
        settings={null}
        keymap={buildKeymap([], {})}
        conflicts={[]}
        startAt={null}
        onSaved={noop}
        onOpenFolder={noop}
        onClose={noop}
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
