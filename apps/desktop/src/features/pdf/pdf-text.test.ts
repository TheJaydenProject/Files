import { expect, test } from "bun:test";
import { openPdf, type PdfSource } from "./pdf-load";
import { allText, contentsOf, findStatus, openPaths } from "./pdf-text";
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

test("copy_all_text_joins_pages_with_breaks", async () => {
  const { doc, task } = await open(
    makePdf({ pages: 3, texts: ["First page", "Second (page)", "Third page"] }),
  );
  // A blank line between pages, so the page breaks survive the paste.
  expect(await allText(doc)).toBe("First page\n\nSecond (page)\n\nThird page");
  await task.destroy();
});

test("contents_tree_keeps_nesting", async () => {
  const outline = [
    {
      title: "Part one",
      page: 1,
      children: [
        { title: "Chapter 1", page: 2 },
        { title: "Chapter 2", page: 5 },
      ],
    },
    {
      title: "Part two",
      page: 8,
      children: [
        {
          title: "Chapter 3",
          page: 9,
          children: [{ title: "Section 3.1", page: 10 }],
        },
      ],
    },
    { title: "Index", page: 12 },
  ];
  const { doc, task } = await open(makePdf({ pages: 12, outline }));
  expect(await contentsOf(doc)).toEqual([
    {
      title: "Part one",
      page: 1,
      children: [
        { title: "Chapter 1", page: 2, children: [] },
        { title: "Chapter 2", page: 5, children: [] },
      ],
    },
    {
      title: "Part two",
      page: 8,
      children: [
        {
          title: "Chapter 3",
          page: 9,
          children: [{ title: "Section 3.1", page: 10, children: [] }],
        },
      ],
    },
    { title: "Index", page: 12, children: [] },
  ]);
  await task.destroy();
});

test("the contents open at their top level, or all the way down with pdf_toc_full", () => {
  const leaf = (title: string, page: number) => ({ title, page, children: [] });
  const tree = [
    { title: "Part one", page: 1, children: [leaf("Chapter 1", 2)] },
    {
      title: "Part two",
      page: 8,
      children: [
        { title: "Chapter 3", page: 9, children: [leaf("Section 3.1", 10)] },
      ],
    },
    leaf("Index", 12),
  ];
  expect(openPaths(tree, false)).toEqual(["0", "1"]);
  expect(openPaths(tree, true)).toEqual(["0", "1", "1.0"]);
  expect(openPaths([], true)).toEqual([]);
});

test("the find box counts the matches, or says there are none", () => {
  expect(findStatus({ current: 3, total: 12 }, false)).toBe("3 of 12");
  expect(findStatus({ current: 0, total: 0 }, true)).toBe("Not found");
  // Still looking: nothing to say yet.
  expect(findStatus({ current: 0, total: 0 }, false)).toBe("");
});

test("a PDF without contents has an empty tree", async () => {
  const { doc, task } = await open(makePdf({ pages: 2 }));
  expect(await contentsOf(doc)).toEqual([]);
  await task.destroy();
});
