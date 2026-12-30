// PDFs the tests make for themselves (no third-party documents in the repo): plain
// ones of any length, with page text and a contents outline, and a password-protected
// one (the standard security handler's RC4, revision 2).
import { createHash } from "node:crypto";

export interface OutlineItem {
  title: string;
  /** Counted from 1. */
  page: number;
  children?: OutlineItem[];
}

export interface PdfSpec {
  pages: number;
  /** Bytes of comment padding each page's content stream, to make a big file. */
  pad?: number;
  /** Each page's text; page n says "Page n" when not given. */
  texts?: string[];
  outline?: OutlineItem[];
}

/** PDF strings escape their parentheses and backslashes. */
const pdfString = (text: string) => text.replace(/[\\()]/g, (c) => `\\${c}`);

/**
 * A PDF with a two-level page tree, as producers write big ones (ten pages to a node,
 * the nodes together near the start), so a reader can reach any page without reading
 * every page before it.
 */
export function makePdf(spec: PdfSpec): Uint8Array {
  const { pages, pad = 0, texts = [], outline = [] } = spec;
  const perNode = 10;
  const nodes = Math.ceil(pages / perNode);
  const nodeObj = (n: number) => 4 + n;
  const pageObj = (i: number) => 4 + nodes + i * 2;
  let next = 4 + nodes + pages * 2;
  const bodies = new Map<number, string>();
  bodies.set(3, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
  const rootKids: string[] = [];
  for (let n = 0; n < nodes; n++) {
    rootKids.push(`${nodeObj(n)} 0 R`);
    const first = n * perNode;
    const last = Math.min(pages, first + perNode);
    const kids: string[] = [];
    for (let i = first; i < last; i++) kids.push(`${pageObj(i)} 0 R`);
    bodies.set(
      nodeObj(n),
      `<< /Type /Pages /Parent 2 0 R /Kids [${kids.join(" ")}] /Count ${last - first} >>`,
    );
  }
  bodies.set(
    2,
    `<< /Type /Pages /Kids [${rootKids.join(" ")}] /Count ${pages} >>`,
  );
  const filler = pad > 0 ? `% ${"x".repeat(pad)}\n` : "";
  for (let i = 0; i < pages; i++) {
    const text = pdfString(texts[i] ?? `Page ${i + 1}`);
    const stream = `${filler}BT /F1 24 Tf 72 720 Td (${text}) Tj ET`;
    const parent = nodeObj(Math.floor(i / perNode));
    bodies.set(
      pageObj(i),
      `<< /Type /Page /Parent ${parent} 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents ${pageObj(i) + 1} 0 R >>`,
    );
    bodies.set(
      pageObj(i) + 1,
      `<< /Length ${stream.length} >>\nstream\n${stream}\nendstream`,
    );
  }
  let catalog = "<< /Type /Catalog /Pages 2 0 R >>";
  if (outline.length > 0) {
    const outlines = next++;
    /** The items' objects under `parent`: a linked list of siblings, each with its own. */
    const add = (items: OutlineItem[], parent: number): number[] => {
      const placed = items.map((item) => ({ item, id: next++ }));
      placed.forEach(({ item, id }, at) => {
        const children = add(item.children ?? [], id);
        const links = [
          `/Title (${pdfString(item.title)})`,
          `/Parent ${parent} 0 R`,
          `/Dest [${pageObj(item.page - 1)} 0 R /Fit]`,
        ];
        const before = placed[at - 1];
        const after = placed[at + 1];
        if (before !== undefined) links.push(`/Prev ${before.id} 0 R`);
        if (after !== undefined) links.push(`/Next ${after.id} 0 R`);
        links.push(...listLinks(children));
        bodies.set(id, `<< ${links.join(" ")} >>`);
      });
      return placed.map(({ id }) => id);
    };
    const top = add(outline, outlines);
    bodies.set(outlines, `<< /Type /Outlines ${listLinks(top).join(" ")} >>`);
    catalog = `<< /Type /Catalog /Pages 2 0 R /Outlines ${outlines} 0 R >>`;
  }
  bodies.set(1, catalog);
  return assemble(bodies, next - 1, "");
}

/** An outline node's links to its first and last child, and how many it has. */
function listLinks(children: readonly number[]): string[] {
  const first = children[0];
  const last = children.at(-1);
  if (first === undefined || last === undefined) return [];
  return [
    `/First ${first} 0 R`,
    `/Last ${last} 0 R`,
    `/Count ${children.length}`,
  ];
}

/** Objects 1..`last` in order, the cross-reference table and the trailer. */
function assemble(
  bodies: Map<number, string>,
  last: number,
  trailerExtra: string,
): Uint8Array {
  const header = "%PDF-1.7\n";
  const parts: string[] = [header];
  let length = header.length;
  const offsets: number[] = [];
  for (let n = 1; n <= last; n++) {
    offsets[n] = length;
    const text = `${n} 0 obj\n${bodies.get(n) ?? "null"}\nendobj\n`;
    parts.push(text);
    length += text.length;
  }
  const lines = [`xref\n0 ${last + 1}\n0000000000 65535 f \n`];
  for (let n = 1; n <= last; n++) {
    lines.push(`${String(offsets[n]).padStart(10, "0")} 00000 n \n`);
  }
  parts.push(
    ...lines,
    `trailer\n<< /Size ${last + 1} /Root 1 0 R${trailerExtra} >>\nstartxref\n${length}\n%%EOF\n`,
  );
  // Every character is a byte: streams hold raw bytes as Latin-1 characters.
  return Uint8Array.from(parts.join(""), (c) => c.charCodeAt(0));
}

const PASSWORD_PAD = Uint8Array.from([
  0x28, 0xbf, 0x4e, 0x5e, 0x4e, 0x75, 0x8a, 0x41, 0x64, 0x00, 0x4e, 0x56, 0xff,
  0xfa, 0x01, 0x08, 0x2e, 0x2e, 0x00, 0xb6, 0xd0, 0x68, 0x3e, 0x80, 0x2f, 0x0c,
  0xa9, 0xfe, 0x64, 0x53, 0x69, 0x7a,
]);

function md5(...parts: Uint8Array[]): Uint8Array {
  const hash = createHash("md5");
  for (const part of parts) hash.update(part);
  return new Uint8Array(hash.digest());
}

/** RC4, as the standard security handler encrypts with it. */
function rc4(key: Uint8Array, data: Uint8Array): Uint8Array {
  const s = Array.from({ length: 256 }, (_, i) => i);
  const at = (list: ArrayLike<number>, i: number) => list[i] ?? 0;
  const swap = (a: number, b: number) => {
    const held = at(s, a);
    s[a] = at(s, b);
    s[b] = held;
  };
  let j = 0;
  for (let i = 0; i < 256; i++) {
    j = (j + at(s, i) + at(key, i % key.length)) & 255;
    swap(i, j);
  }
  const out = new Uint8Array(data.length);
  let i = 0;
  j = 0;
  for (let k = 0; k < data.length; k++) {
    i = (i + 1) & 255;
    j = (j + at(s, i)) & 255;
    swap(i, j);
    out[k] = at(data, k) ^ at(s, (at(s, i) + at(s, j)) & 255);
  }
  return out;
}

const hex = (bytes: Uint8Array) =>
  Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");

/** A one-page PDF that opens only with `password` (RC4, 40-bit key, revision 2). */
export function encryptedPdf(password: string, text: string): Uint8Array {
  const typed = new TextEncoder().encode(password).slice(0, 32);
  const padded = new Uint8Array(32);
  padded.set(typed);
  padded.set(PASSWORD_PAD.slice(0, 32 - typed.length), typed.length);
  const id = md5(new TextEncoder().encode("files-test-document"));
  const permissions = -44;
  const p = new Uint8Array(new Int32Array([permissions]).buffer);
  const owner = rc4(md5(padded).slice(0, 5), padded);
  const key = md5(padded, owner, p, id).slice(0, 5);
  const user = rc4(key, PASSWORD_PAD);
  const objectKey = (n: number) =>
    md5(key, Uint8Array.from([n & 255, (n >> 8) & 255, (n >> 16) & 255, 0, 0]));
  const stream = new TextEncoder().encode(
    `BT /F1 24 Tf 72 720 Td (${pdfString(text)}) Tj ET`,
  );
  const sealed = String.fromCharCode(...rc4(objectKey(5).slice(0, 10), stream));
  const bodies = new Map<number, string>([
    [1, "<< /Type /Catalog /Pages 2 0 R >>"],
    [2, "<< /Type /Pages /Kids [4 0 R] /Count 1 >>"],
    [3, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"],
    [
      4,
      "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents 5 0 R >>",
    ],
    [5, `<< /Length ${sealed.length} >>\nstream\n${sealed}\nendstream`],
    [
      6,
      `<< /Filter /Standard /V 1 /R 2 /O <${hex(owner)}> /U <${hex(user)}> /P ${permissions} >>`,
    ],
  ]);
  return assemble(bodies, 6, ` /Encrypt 6 0 R /ID [<${hex(id)}> <${hex(id)}>]`);
}
