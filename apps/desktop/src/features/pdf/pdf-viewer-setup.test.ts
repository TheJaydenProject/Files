import { expect, test } from "bun:test";
import {
  keepLinksIn,
  type LinkService,
  PDF_LINK_NOTICE,
  readerViewerOptions,
} from "./pdf-viewer-setup";
import { pdfjs } from "./test-pdfjs";

/** pdf.js's link service as far as links out go (pdf_viewer.mjs addLinkAttributes). */
class PdfJsLinks implements LinkService {
  externalLinkEnabled = true;
  addLinkAttributes(link: HTMLAnchorElement, url: string): void {
    if (this.externalLinkEnabled) {
      link.href = url;
      link.title = url;
    } else {
      link.href = "";
      link.title = `Disabled: ${url}`;
      link.onclick = () => false;
    }
  }
}

test("links out of a PDF never open, and a click says so", () => {
  let told = 0;
  const links = keepLinksIn(new PdfJsLinks(), () => {
    told += 1;
  });
  expect(links.externalLinkEnabled).toBe(false);
  const link = {} as HTMLAnchorElement;
  links.addLinkAttributes(link, "https://example.com/tracker");
  // No address to go to: the window stays the reader.
  expect(link.href).toBe("");
  const click = link.onclick as unknown as () => boolean;
  expect(click()).toBe(false);
  expect(told).toBe(1);
  expect(PDF_LINK_NOTICE).toBe(
    "Links out of a PDF don't open from the reader.",
  );
});

test("a PDF's forms show as filled in, and can't be typed in", () => {
  const options = readerViewerOptions(pdfjs);
  expect(options.annotationMode).toBe(pdfjs.AnnotationMode.ENABLE);
  expect(options.annotationEditorMode).toBe(pdfjs.AnnotationEditorType.NONE);
});
