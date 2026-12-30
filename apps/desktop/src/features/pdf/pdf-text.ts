// A PDF's text and its contents (bookmarks), read through pdf.js for "Copy all text"
// (Ctrl+Shift+A) and the contents sidebar (F4).
import type { PDFDocumentProxy } from "pdfjs-dist";

/** One page's text: its items in order, a new line where pdf.js says a line ends. */
async function pageText(doc: PDFDocumentProxy, page: number): Promise<string> {
  const { items } = await (await doc.getPage(page)).getTextContent();
  let text = "";
  for (const item of items) {
    if (!("str" in item)) continue;
    text += item.str;
    if (item.hasEOL) text += "\n";
  }
  return text.trimEnd();
}

/**
 * Every page's text, pages apart by a blank line so the page breaks survive a paste.
 * `onPage` hears how far it has got: a long PDF takes a while.
 */
export async function allText(
  doc: PDFDocumentProxy,
  onPage?: (page: number) => void,
): Promise<string> {
  const pages: string[] = [];
  for (let page = 1; page <= doc.numPages; page++) {
    pages.push(await pageText(doc, page));
    onPage?.(page);
  }
  return pages.join("\n\n");
}

/** What the find box says: "3 of 12", "Not found", or nothing while it looks. */
export function findStatus(
  matches: { current: number; total: number },
  notFound: boolean,
): string {
  if (matches.total > 0) return `${matches.current} of ${matches.total}`;
  return notFound ? "Not found" : "";
}

/** A contents entry: its title, the page it leads to (null when it names none), and its own entries. */
export interface ContentsNode {
  title: string;
  page: number | null;
  children: ContentsNode[];
}

/** pdf.js's outline item, as far as the contents read it. */
interface OutlineItem {
  title: string;
  dest: string | unknown[] | null;
  items: OutlineItem[];
}

/** The page an outline destination leads to, counted from 1; null when it names none. */
async function pageOf(
  doc: PDFDocumentProxy,
  dest: OutlineItem["dest"],
): Promise<number | null> {
  try {
    const explicit =
      typeof dest === "string" ? await doc.getDestination(dest) : dest;
    const target = Array.isArray(explicit) ? explicit[0] : null;
    if (typeof target === "number") return target + 1;
    if (target !== null && typeof target === "object") {
      return (
        (await doc.getPageIndex(target as { num: number; gen: number })) + 1
      );
    }
  } catch {
    // A broken destination leaves its entry in the tree, pointing nowhere.
  }
  return null;
}

async function nodesOf(
  doc: PDFDocumentProxy,
  items: readonly OutlineItem[],
): Promise<ContentsNode[]> {
  return Promise.all(
    items.map(async (item) => ({
      title: item.title,
      page: await pageOf(doc, item.dest),
      children: await nodesOf(doc, item.items ?? []),
    })),
  );
}

/**
 * The entries shown open, by path ("0", "1.0", ...): those with entries of their own at
 * the top level, or at every level when `full` (`viewer.pdf_toc_full`).
 */
export function openPaths(
  nodes: readonly ContentsNode[],
  full: boolean,
): string[] {
  const walk = (list: readonly ContentsNode[], prefix: string): string[] =>
    list.flatMap((node, at) => {
      if (node.children.length === 0) return [];
      const path = prefix === "" ? String(at) : `${prefix}.${at}`;
      return [path, ...(full ? walk(node.children, path) : [])];
    });
  return walk(nodes, "");
}

/** The whole bookmark tree, nesting kept; empty for a PDF that has none. */
export async function contentsOf(
  doc: PDFDocumentProxy,
): Promise<ContentsNode[]> {
  const outline = (await doc.getOutline()) as OutlineItem[] | null;
  return outline === null ? [] : nodesOf(doc, outline);
}
