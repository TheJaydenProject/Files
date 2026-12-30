// Books the tests write for themselves (none are downloaded): a MOBI 6 file and an EPUB
// chapter that tries every way a page can run a script.

const encoder = new TextEncoder();

/** The bytes as one buffer. */
function joined(parts: readonly Uint8Array[]): Uint8Array {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const part of parts) {
    out.set(part, at);
    at += part.length;
  }
  return out;
}

/**
 * A MOBI 6 book: a PalmDOC database of a header record, one uncompressed text record
 * holding `html`, and a "picture" record of `pictureBytes` zeros after it, the part a
 * reader that reads by ranges never needs to open the book. `encryption` is the PalmDOC
 * header's DRM field: 0 for none, 1 or 2 for a protected book.
 */
export function makeMobi(
  html: string,
  pictureBytes: number,
  encryption = 0,
): Uint8Array {
  const text = encoder.encode(html);
  // Record 0: the PalmDOC header (16 bytes), then the MOBI header (232 bytes).
  const header = new Uint8Array(248);
  const h = new DataView(header.buffer);
  h.setUint16(0, 1); // no compression
  h.setUint32(4, text.length);
  h.setUint16(8, 1); // one text record
  h.setUint16(10, 4096);
  h.setUint16(12, encryption);
  header.set(encoder.encode("MOBI"), 16);
  h.setUint32(20, 232);
  h.setUint32(24, 2); // a book
  h.setUint32(28, 65001); // UTF-8
  h.setUint32(32, 1);
  h.setUint32(36, 6); // MOBI 6, not KF8
  h.setUint32(84, 248); // the title: empty, after the header
  h.setUint32(88, 0);
  h.setUint32(108, 2); // the first picture is record 2
  h.setUint32(244, 0xffffffff); // no index
  const records = [header, text, new Uint8Array(pictureBytes)];
  // The database header (78 bytes), the record list, two bytes of gap, the records.
  const pdb = new Uint8Array(78);
  pdb.set(encoder.encode("novel"), 0);
  pdb.set(encoder.encode("BOOKMOBI"), 60);
  new DataView(pdb.buffer).setUint16(76, records.length);
  const list = new Uint8Array(records.length * 8);
  let offset = pdb.length + list.length + 2;
  records.forEach((record, i) => {
    new DataView(list.buffer).setUint32(i * 8, offset);
    offset += record.length;
  });
  return joined([pdb, list, new Uint8Array(2), ...records]);
}

/**
 * An EPUB chapter as foliate-js hands it on, which tries each way of running a script:
 * a script element, an onload handler and a javascript: link. A `<head>` inside a
 * comment comes first, to catch an insertion that looks for the text alone.
 */
export const HOSTILE_CHAPTER = `<?xml version="1.0" encoding="utf-8"?>
<!-- <head> is mentioned here, before the real one -->
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>One</title><script>parent.document.title = "ran"</script></head><body onload="parent.document.title = 'ran'"><p>One</p><a href="javascript:parent.document.title='ran'">Go</a></body></html>`;
