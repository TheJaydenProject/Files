import { expect, test } from "bun:test";
import {
  fetchSource,
  openPdf,
  type PdfSource,
  passwordPrompt,
  RANGE_CHUNK,
  whyNotOpened,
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
