import { expect, test } from "bun:test";
import type { PDFDocumentProxy } from "pdfjs-dist";
import {
  INK_DEFAULT_COLOR,
  InkSaver,
  InkWatch,
  type InkWriter,
  inkColorOf,
  inkHexOf,
  inkTail,
  inkWidthOf,
  pdfInkWriter,
  ReaderClose,
  saveThenClose,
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

test("the window hears every change to the ink, an undone stroke too", async () => {
  const { doc, task } = await open(makePdf({ pages: 1 }));
  let changes = 0;
  const stop = watchInk(doc, () => {
    changes += 1;
  });
  drawStroke(doc, 0, 100, 200);
  // pdf.js's own hook says only the first change; a save between doesn't reset it here.
  drawStroke(doc, 1, 300, 400);
  doc.annotationStorage.remove("pdfjs_internal_editor_1");
  expect(changes).toBe(3);
  stop();
  drawStroke(doc, 2, 100, 400);
  expect(changes).toBe(3);
  await task.destroy();
});

/** A writer whose saves the test finishes by hand, noting how many run at once. */
function heldWriter(drawn: () => string) {
  const pending: ((why: string | null) => void)[] = [];
  let running = 0;
  let mostAtOnce = 0;
  const written: string[] = [];
  const writer: InkWriter = {
    drawn,
    write: () => {
      written.push(drawn());
      running += 1;
      mostAtOnce = Math.max(mostAtOnce, running);
      return new Promise<string | null>((resolve) => {
        pending.push((why) => {
          running -= 1;
          resolve(why);
        });
      });
    },
  };
  const finish = async (why: string | null = null) => {
    pending.shift()?.(why);
    await Bun.sleep(0);
  };
  return { writer, written, finish, mostAtOnce: () => mostAtOnce };
}

test("one ink save at a time: one asked for meanwhile saves after it", async () => {
  let drawn = "one stroke";
  const { writer, written, finish, mostAtOnce } = heldWriter(() => drawn);
  const saver = new InkSaver(writer);
  drawn = "two strokes";
  const first = saver.save();
  // Esc twice, or the stroke saver and Esc together: the second waits for the first.
  drawn = "three strokes";
  const second = saver.save();
  const third = saver.save();
  expect(written).toEqual(["two strokes"]);
  await finish();
  // Then one more save, of everything drawn meanwhile.
  expect(written).toEqual(["two strokes", "three strokes"]);
  await finish();
  expect(await Promise.all([first, second, third])).toEqual([null, null, null]);
  expect(mostAtOnce()).toBe(1);
  expect(saver.isUnsaved).toBe(false);
});

test("nothing drawn since the last save writes nothing", async () => {
  let drawn = "";
  const { writer, written, finish } = heldWriter(() => drawn);
  const saver = new InkSaver(writer);
  // Opened and closed, or ink turned on and off, without a stroke.
  expect(saver.isUnsaved).toBe(false);
  expect(await saver.save()).toBeNull();
  expect(written).toEqual([]);
  drawn = "a stroke";
  expect(saver.isUnsaved).toBe(true);
  const saved = saver.save();
  await finish();
  expect(await saved).toBeNull();
  expect(await saver.save()).toBeNull();
  expect(written).toEqual(["a stroke"]);
});

test("a save that fails says why, and the next one tries again", async () => {
  let drawn = "";
  const { writer, written, finish } = heldWriter(() => drawn);
  const saver = new InkSaver(writer);
  drawn = "a stroke";
  const failed = saver.save();
  await finish("The disk is full.");
  expect(await failed).toBe("The disk is full.");
  expect(saver.isUnsaved).toBe(true);
  const again = saver.save();
  await finish();
  expect(await again).toBeNull();
  expect(written).toEqual(["a stroke", "a stroke"]);
});

test("closing waits for the ink; a save that fails keeps the window open", async () => {
  const told: string[] = [];
  const close = () => told.push("closed");
  const refused = (why: string) => told.push(why);
  await saveThenClose(async () => null, close, refused);
  await saveThenClose(async () => "This place is read-only.", close, refused);
  // The reason is shown, with Close without saving, and the window stays.
  expect(told).toEqual(["closed", "This place is read-only."]);
});

test("a reader tells Files when it holds ink the file doesn't, and when it holds none", () => {
  // Review H1: Files can only ask about ink it hears of.
  let isUnsaved = false;
  const told: boolean[] = [];
  const watch = new InkWatch((unsaved) => told.push(unsaved));
  watch.setSaver({
    get isUnsaved() {
      return isUnsaved;
    },
  });
  expect(told).toEqual([]);
  // The pen goes down: a stroke the document doesn't hold until it is committed.
  watch.drawing();
  watch.drawing();
  expect(told).toEqual([true]);
  // Committed into the document; saved shortly after.
  isUnsaved = true;
  watch.committed();
  expect(told).toEqual([true]);
  isUnsaved = false;
  watch.checked();
  expect(told).toEqual([true, false]);
  // A tap that drew nothing.
  watch.drawing();
  watch.committed();
  expect(told).toEqual([true, false, true, false]);
  // A save refused leaves the ink unsaved.
  isUnsaved = true;
  watch.checked();
  expect(told).toEqual([true, false, true, false, true]);
  // Asked to save as Files quits: the answer goes even when nothing changed.
  watch.report();
  expect(told).toEqual([true, false, true, false, true, true]);
  // The document is read again, or the window closes: its ink went with it.
  watch.setSaver(null);
  expect(told).toEqual([true, false, true, false, true, true, false]);
});

test("a close a question held, and Files stayed, can start again", async () => {
  // Review H2: the reader saved and closed, Rust held the close for the quit question,
  // Cancel; X, Esc and Alt+F4 did nothing from then on.
  const told: string[] = [];
  const steps = {
    save: async () => {
      told.push("saved");
      return null;
    },
    close: () => told.push("closed"),
    refused: (why: string) => told.push(why),
  };
  const close = new ReaderClose();
  close.start(steps);
  // A second X while the first close is under way starts nothing.
  close.start(steps);
  await Bun.sleep(0);
  expect(told).toEqual(["saved", "closed"]);
  close.held();
  close.start(steps);
  await Bun.sleep(0);
  expect(told).toEqual(["saved", "closed", "saved", "closed"]);
  // A save refused leaves the window open, and its next close starts again too.
  told.length = 0;
  const refusing = new ReaderClose();
  refusing.start({ ...steps, save: async () => "This place is read-only." });
  await Bun.sleep(0);
  refusing.start(steps);
  await Bun.sleep(0);
  expect(told).toEqual(["This place is read-only.", "saved", "closed"]);
});

test("a save pdf.js can't make says why rather than closing on it", async () => {
  const broken = {
    annotationStorage: { serializable: { hash: "a stroke" } },
    saveDocument: async () => {
      throw new Error("Worker was destroyed");
    },
  } as unknown as PDFDocumentProxy;
  const writer = pdfInkWriter(broken, 100, async () => null);
  expect(await writer.write()).toBe(
    "The ink wasn't saved: Worker was destroyed",
  );
});

test("a stroke undone after a save is saved too: the file loses it", async () => {
  const original = makePdf({ pages: 1 });
  const { doc, task } = await open(original);
  let file = original;
  const saver = new InkSaver(
    pdfInkWriter(doc, original.length, async (tail) => {
      file = joined(original, tail);
      return null;
    }),
  );
  drawStroke(doc, 0, 100, 200);
  expect(await saver.save()).toBeNull();
  expect(await inkOn(file)).toHaveLength(1);
  // pdf.js takes an undone stroke out of its storage without calling it a change.
  doc.annotationStorage.remove("pdfjs_internal_editor_0");
  expect(saver.isUnsaved).toBe(true);
  expect(await saver.save()).toBeNull();
  expect(await inkOn(file)).toHaveLength(0);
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
