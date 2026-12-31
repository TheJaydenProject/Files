import { expect, test } from "bun:test";
import { JSDOM } from "jsdom";
import { renderToStaticMarkup } from "react-dom/server";
import type { Row_Serialize } from "../../bindings";
import { DetailsRow } from "./details-row";

const noop = () => {};

function rendered(row: Row_Serialize | undefined): Document {
  const html = renderToStaticMarkup(
    <DetailsRow
      index={3}
      row={row}
      isCursor={true}
      isSelected={false}
      nowMs={1_798_718_400_000}
      folder={String.raw`C:\work`}
      iconSize={16}
      rowHeight={24}
      thumbs={null}
      pictureSize={16}
      columns={[]}
      onPress={noop}
      onOpen={noop}
      renaming={null}
      onRenameDone={noop}
    />,
  );
  return new JSDOM(`<body>${html}</body>`).window.document;
}

/** What a screen reader reads for an element, roughly: text, skipping hidden parts. */
function readOut(node: Node): string {
  if (node.nodeType === 3) return node.textContent ?? "";
  const element = node as Element;
  if (element.getAttribute?.("aria-hidden") === "true") return "";
  const label = element.getAttribute?.("aria-label");
  if (label !== null && label !== undefined) return label;
  return [...node.childNodes].map(readOut).join("");
}

test("a row reads its file name before its git state (Narrator on the list)", () => {
  // Review B-13: the badge came first, so rows read "Clean notes.txt".
  const document = rendered({
    id: 9,
    name: "notes.txt",
    isDir: false,
    size: 2048,
    modifiedMs: 1_798_718_400_000,
    attributes: 32,
    typeName: "Text Document",
    drive: null,
    selected: false,
    values: [],
    group: null,
    git: "clean",
    folder: null,
    cloud: null,
  });
  const row = document.querySelector('[role="row"]');
  expect(row).not.toBeNull();
  expect(readOut(row as Element).trim()).toMatch(/^notes\.txt\W+Clean/i);
});

test("a OneDrive file shows its state after its name, and reads it there (B-28)", () => {
  const document = rendered({
    id: 9,
    name: "report.docx",
    isDir: false,
    size: 2048,
    modifiedMs: 1_798_718_400_000,
    attributes: 0x40_0420,
    typeName: "Word Document",
    drive: null,
    selected: false,
    values: [],
    group: null,
    git: null,
    folder: null,
    cloud: "onlineOnly",
  });
  const row = document.querySelector('[role="row"]');
  expect(row?.querySelector('[data-cloud="onlineOnly"]')).not.toBeNull();
  expect(readOut(row as Element).trim()).toBe("report.docx, Online only");
});

test("a row not read yet has a name", () => {
  const row = rendered(undefined).querySelector('[role="row"]');
  expect(row?.getAttribute("aria-label")).toBe("Not read yet");
});
