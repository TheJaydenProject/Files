import { expect, test } from "bun:test";
import type { PDFDocumentProxy } from "pdfjs-dist";
import {
  INK_DEFAULT_COLOR,
  inkColorOf,
  inkHexOf,
  inkTail,
  inkWidthOf,
  watchInk,
} from "./ink";
import { openPdf, type PdfSource } from "./pdf-load";
import { pdfjs, testAssets } from "./test-pdfjs";
import { makePdf } from "./test-pdfs";

const inMemory = (bytes: Uint8Array): PdfSource => ({
  size: bytes.length,
  read: async (begin, end) => bytes.slice(begin, end),
});

async function open(bytes: Uint8Array) {
  const opening = openPdf(pdfjs, inMemory(bytes), { assets: testAssets });
  return { doc: await opening.done, task: opening.task };
}

/** A stroke as pdf.js's ink editor hands it to the document's annotation storage. */
function drawStroke(
  doc: PDFDocumentProxy,
  id: number,
  from: number,
  to: number,
) {
  doc.annotationStorage.setValue(`pdfjs_internal_editor_${id}`, {
    annotationType: pdfjs.AnnotationEditorType.INK,
    color: inkColorOf(INK_DEFAULT_COLOR),
    thickness: inkWidthOf(2),
    opacity: 1,
    paths: {
      lines: [
        [
          Number.NaN,
          Number.NaN,
          Number.NaN,
          Number.NaN,
          from,
          from,
          Number.NaN,
          Number.NaN,
          Number.NaN,
          Number.NaN,
          to,
          to,
        ],
      ],
      points: [[from, from, to, to]],
    },
    pageIndex: 0,
    rect: [from - 10, from - 10, to + 10, to + 10],
    rotation: 0,
    structTreeParentId: null,
  });
}

function joined(head: Uint8Array, tail: Uint8Array): Uint8Array {
  const out = new Uint8Array(head.length + tail.length);
  out.set(head);
  out.set(tail, head.length);
  return out;
}

async function inkOn(bytes: Uint8Array) {
  const { doc, task } = await open(bytes);
  const annotations = await (await doc.getPage(1)).getAnnotations();
  await task.destroy();
  return annotations.filter((a) => a.subtype === "Ink");
}

test("ink_survives_save_and_reopen", async () => {
  const original = makePdf({ pages: 1 });
  const { doc, task } = await open(original);
  let changes = 0;
  const stop = watchInk(doc, () => {
    changes += 1;
  });
  drawStroke(doc, 0, 100, 200);
  // A stroke tells the window there is ink to save.
  expect(changes).toBe(1);
  stop();
  const tail = await inkTail(doc, original.length);
  // The file is what pdf.js read, then its update: the original bytes are untouched.
  const saved = joined(original, tail);
  const ink = await inkOn(saved);
  expect(ink).toHaveLength(1);
  expect(Array.from(ink[0]?.color ?? [])).toEqual([229, 72, 77]);
  // A second save after another stroke replaces the first update, not piles on it.
  drawStroke(doc, 1, 300, 400);
  const second = joined(original, await inkTail(doc, original.length));
  expect(await inkOn(second)).toHaveLength(2);
  await task.destroy();
});

test("ink's colour and width come from the settings, a hand edit kept in range", () => {
  expect(inkHexOf("#E5484D")).toBe("#e5484d");
  expect(inkHexOf("not a colour")).toBe("#e5484d");
  expect(inkColorOf("#e5484d")).toEqual([229, 72, 77]);
  expect(inkColorOf("#00FF7f")).toEqual([0, 255, 127]);
  expect(inkColorOf("red")).toEqual([229, 72, 77]);
  expect(inkWidthOf(2)).toBe(2);
  expect(inkWidthOf(0)).toBe(1);
  expect(inkWidthOf(99)).toBe(20);
  expect(inkWidthOf(Number.NaN)).toBe(2);
});
