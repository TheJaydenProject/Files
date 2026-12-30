import { expect, test } from "bun:test";
import { inkTail } from "./ink";
import {
  fetchSource,
  openPdf,
  type PdfSource,
  passwordPrompt,
  RANGE_CHUNK,
  watchPages,
  whyNotOpened,
  whyPageNotShown,
  whyReadingStopped,
} from "./pdf-load";
import { pdfjs, testAssets } from "./test-pdfjs";
import { encryptedPdf, makePdf } from "./test-pdfs";

/** A source over bytes in memory that notes every range asked for. */
function memorySource(bytes: Uint8Array) {
  const asked: [number, number][] = [];
  const source: PdfSource = {
    size: bytes.length,
    read: async (begin, end) => {
      asked.push([begin, end]);
      return bytes.slice(begin, end);
    },
  };
  return { source, asked };
}

test("big_pdf_reads_ranges_only", async () => {
  // 2,000 pages of about 10 KB each: a 20 MB file read only as far as page 1 needs.
  const bytes = makePdf({ pages: 2000, pad: 10_000 });
  const { source, asked } = memorySource(bytes);
  const opening = openPdf(pdfjs, source, { assets: testAssets });
  const doc = await opening.done;
  const page = await doc.getPage(1);
  await page.getOperatorList();
  const read = asked.reduce((sum, [begin, end]) => sum + (end - begin), 0);
  expect(doc.numPages).toBe(2000);
  // Every read named its range, none more than a chunk or two.
  for (const [begin, end] of asked) {
    expect(end).toBeGreaterThan(begin);
    expect(end - begin).toBeLessThanOrEqual(4 * RANGE_CHUNK);
  }
  expect(read / bytes.length).toBeLessThan(0.1);
  await opening.task.destroy();
});

test("truncated_pdf_shows_reason", async () => {
  const whole = makePdf({ pages: 3 });
  const cut = whole.slice(0, Math.floor(whole.length / 3));
  const opening = openPdf(pdfjs, memorySource(cut).source, {
    assets: testAssets,
  });
  const failure = await opening.done.then(
    () => null,
    (e: unknown) => e,
  );
  expect(failure).not.toBeNull();
  expect(whyNotOpened(failure)).toBe(
    "This PDF is damaged: Invalid PDF structure.",
  );
  await opening.task.destroy();
});

test("a part is asked for with an HTTP range, and only a part answer is taken", async () => {
  const sent: { url: string; range: string | null }[] = [];
  const answer = (status: number) =>
    (async (url: string | URL | Request, init?: RequestInit) => {
      const headers = new Headers(init?.headers);
      sent.push({ url: String(url), range: headers.get("Range") });
      return new Response(new Uint8Array([1, 2, 3]), { status });
    }) as typeof fetch;
  const source = fetchSource(
    "http://files-file.localhost/abc",
    100,
    answer(206),
  );
  expect(Array.from(await source.read(10, 13))).toEqual([1, 2, 3]);
  expect(sent).toEqual([
    { url: "http://files-file.localhost/abc", range: "bytes=10-12" },
  ]);
  // A server that ignored the range, or a token gone stale, is a failed read.
  const whole = fetchSource(
    "http://files-file.localhost/abc",
    100,
    answer(200),
  );
  await expect(whole.read(10, 13)).rejects.toThrow("couldn't be read");
  const gone = fetchSource("http://files-file.localhost/abc", 100, answer(404));
  await expect(gone.read(0, 3)).rejects.toThrow("couldn't be read");
  // After a rename the window reads through its new token.
  let token = "old";
  const renamed = fetchSource(
    () => `http://files-file.localhost/${token}`,
    100,
    answer(206),
  );
  token = "new";
  await renamed.read(0, 3);
  expect(sent.at(-1)?.url).toBe("http://files-file.localhost/new");
});

/** Rust's most in one `files-file` answer (protocols.rs PART_MAX). */
const PART_MAX = 16 << 20;

/**
 * A `files-file` server over `bytes` that answers each range with at most `cap` bytes,
 * as Rust does, and says which in Content-Range.
 */
function cappedFetch(bytes: Uint8Array, cap: number) {
  const asked: string[] = [];
  const fetcher = (async (_url: string | URL | Request, init?: RequestInit) => {
    const range = new Headers(init?.headers).get("Range") ?? "";
    asked.push(range);
    const [, from = "0", to = "0"] = /bytes=(\d+)-(\d+)/.exec(range) ?? [];
    const first = Number(from);
    const last = Math.min(Number(to), first + cap - 1, bytes.length - 1);
    return new Response(bytes.slice(first, last + 1), {
      status: 206,
      headers: { "Content-Range": `bytes ${first}-${last}/${bytes.length}` },
    });
  }) as typeof fetch;
  return { asked, fetcher };
}

test("a range longer than one answer holds is read in several, as one part", async () => {
  const bytes = Uint8Array.from({ length: 2500 }, (_, i) => i & 255);
  const { asked, fetcher } = cappedFetch(bytes, 1000);
  const source = fetchSource("http://files-file.localhost/abc", 2500, fetcher);
  const part = await source.read(100, 2450);
  expect(part.length).toBe(2350);
  expect(Array.from(part)).toEqual(Array.from(bytes.slice(100, 2450)));
  expect(asked).toEqual([
    "bytes=100-2449",
    "bytes=1100-2449",
    "bytes=2100-2449",
  ]);
});

test("an answer from the wrong place, or with nothing in it, is a failed read", async () => {
  const answer = (body: Uint8Array<ArrayBuffer>, contentRange: string) =>
    (async () =>
      new Response(body, {
        status: 206,
        headers: { "Content-Range": contentRange },
      })) as unknown as typeof fetch;
  const wrong = fetchSource(
    "http://files-file.localhost/abc",
    100,
    answer(new Uint8Array(10), "bytes 0-9/100"),
  );
  await expect(wrong.read(50, 60)).rejects.toThrow("couldn't be read");
  const empty = fetchSource(
    "http://files-file.localhost/abc",
    100,
    answer(new Uint8Array(0), "bytes 50-49/100"),
  );
  await expect(empty.read(50, 60)).rejects.toThrow("couldn't be read");
});

test("ink saves on a 40 MB PDF read through 16 MB answers", async () => {
  const bytes = makePdf({ pages: 4000, pad: 10_000 });
  expect(bytes.length).toBeGreaterThan(40_000_000);
  const { fetcher } = cappedFetch(bytes, PART_MAX);
  const opening = openPdf(
    pdfjs,
    fetchSource("http://files-file.localhost/big", bytes.length, fetcher),
    { assets: testAssets },
  );
  const doc = await opening.done;
  doc.annotationStorage.setValue("pdfjs_internal_editor_0", {
    annotationType: pdfjs.AnnotationEditorType.INK,
    color: [229, 72, 77],
    thickness: 2,
    opacity: 1,
    paths: {
      lines: [[NaN, NaN, NaN, NaN, 100, 100, NaN, NaN, NaN, NaN, 200, 200]],
      points: [[100, 100, 200, 200]],
    },
    pageIndex: 0,
    rect: [90, 90, 210, 210],
    rotation: 0,
    structTreeParentId: null,
  });
  // The save reads the whole file first: every part of it, 16 MB at a time.
  const tail = await inkTail(doc, bytes.length);
  expect(new TextDecoder("latin1").decode(tail)).toContain("/Ink");
  await opening.task.destroy();
}, 120_000);

test("a damaged 20 MB PDF opens through 16 MB answers", async () => {
  const whole = makePdf({ pages: 2000, pad: 10_000 });
  // The cross-reference table's place is wrong (all zeros): pdf.js reads the whole
  // file to rebuild it.
  const end = new TextDecoder("latin1").decode(whole.slice(-40));
  const from = end.indexOf("startxref\n") + "startxref\n".length;
  const to = end.indexOf("\n", from);
  const broken = whole.slice();
  broken.fill(0x30, whole.length - 40 + from, whole.length - 40 + to);
  expect(broken.length).toBeGreaterThan(PART_MAX);
  const { fetcher } = cappedFetch(broken, PART_MAX);
  const opening = openPdf(
    pdfjs,
    fetchSource("http://files-file.localhost/bad", broken.length, fetcher),
    { assets: testAssets },
  );
  const doc = await opening.done;
  expect(doc.numPages).toBe(2000);
  const page = await doc.getPage(1);
  const words = await page.getTextContent();
  expect(words.items.map((i) => ("str" in i ? i.str : ""))).toContain("Page 1");
  await opening.task.destroy();
}, 120_000);

/** Waits until `isDone` holds, five seconds at most. */
async function waitFor(isDone: () => boolean): Promise<void> {
  for (let waited = 0; !isDone() && waited < 5000; waited += 10) {
    await Bun.sleep(10);
  }
}

test("a read that fails after the PDF opened says why", async () => {
  const bytes = makePdf({ pages: 2000, pad: 10_000 });
  let isGone = false;
  const failures: unknown[] = [];
  const opening = openPdf(
    pdfjs,
    {
      size: bytes.length,
      read: async (begin, end) => {
        if (isGone) throw new Error("The PDF couldn't be read (404).");
        return bytes.slice(begin, end);
      },
    },
    { assets: testAssets, onFailure: (e) => failures.push(e) },
  );
  const doc = await opening.done;
  // Deleted, moved, or its USB drive pulled while it's open: a later page can't be read.
  isGone = true;
  void doc.getPage(1500).catch(() => {});
  await waitFor(() => failures.length > 0);
  expect(failures.map(whyReadingStopped)).toEqual([
    "The rest of this PDF couldn't be read: The PDF couldn't be read (404).",
  ]);
});

test("a page pdf.js can't get or draw says which, and why", async () => {
  const opening = openPdf(pdfjs, memorySource(makePdf({ pages: 3 })).source, {
    assets: testAssets,
  });
  const doc = await opening.done;
  const failed: string[] = [];
  watchPages(doc, (page, e) => failed.push(whyPageNotShown(page, e)));
  expect((await doc.getPage(2)).pageNumber).toBe(2);
  await expect(doc.getPage(9)).rejects.toThrow();
  expect(failed).toEqual(["Page 9 couldn't be read: Invalid page request."]);
  // A page that fails to draw is named the same way.
  const damaged = Object.assign(new Error("Bad FCHECK in flate stream"), {
    name: "FormatError",
  });
  expect(whyPageNotShown(3, damaged)).toBe(
    "Page 3 couldn't be read: Bad FCHECK in flate stream",
  );
  expect(whyPageNotShown(7, "odd")).toBe("Page 7 couldn't be read: odd");
  await opening.task.destroy();
});

test("encrypted_pdf_asks_for_password", async () => {
  const asked: boolean[] = [];
  const opening = openPdf(
    pdfjs,
    memorySource(encryptedPdf("secret", "Locked text")).source,
    {
      assets: testAssets,
      // A miss first: the second ask says the first was wrong.
      askPassword: async (wrong) => {
        asked.push(wrong);
        return wrong ? "secret" : "guess";
      },
    },
  );
  const doc = await opening.done;
  expect(asked).toEqual([false, true]);
  const page = await doc.getPage(1);
  const text = await page.getTextContent();
  expect(text.items.map((i) => ("str" in i ? i.str : ""))).toContain(
    "Locked text",
  );
  // The prompt's words after a miss.
  expect(passwordPrompt(false)).toBe("This PDF needs a password.");
  expect(passwordPrompt(true)).toBe("Wrong password");
  await opening.task.destroy();
});

test("giving up on the password says the PDF needs it", async () => {
  const opening = openPdf(
    pdfjs,
    memorySource(encryptedPdf("secret", "Locked text")).source,
    { assets: testAssets, askPassword: async () => null },
  );
  const failure = await opening.done.then(
    () => null,
    (e: unknown) => e,
  );
  expect(whyNotOpened(failure)).toBe("This PDF needs its password to open.");
});

test("other failures say what went wrong in plain words", () => {
  const named = (name: string, message: string) =>
    Object.assign(new Error(message), { name });
  expect(
    whyNotOpened(named("InvalidPDFException", "Invalid PDF structure.")),
  ).toBe("This PDF is damaged: Invalid PDF structure.");
  expect(whyNotOpened(named("FormatError", "Bad FCHECK in flate stream"))).toBe(
    "This PDF is damaged: Bad FCHECK in flate stream",
  );
  expect(whyNotOpened(new Error("The PDF couldn't be read (404)."))).toBe(
    "This PDF couldn't be opened: The PDF couldn't be read (404).",
  );
  expect(whyNotOpened("odd")).toBe("This PDF couldn't be opened: odd");
});
