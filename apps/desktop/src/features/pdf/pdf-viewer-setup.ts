// How the reader sets pdf.js's viewer up: links out of the PDF never open (DESIGN 11,
// D-10: navigation away is blocked), and its forms show as filled in but take no typing
// (final review I4, I6).
import type { PdfLib } from "./pdf-load";

/** The books reader's words, for a PDF (final review I4). */
export const PDF_LINK_NOTICE = "Links out of a PDF don't open from the reader.";

/** pdf.js's link service, as far as links out of the document go. */
export interface LinkService {
  externalLinkEnabled: boolean;
  addLinkAttributes(
    link: HTMLAnchorElement,
    url: string,
    newWindow?: boolean,
  ): void;
}

/**
 * Keeps links out of the PDF closed: pdf.js gives them no address (the window would
 * become the web page, with no way back), and a click on one tells `onClicked`.
 */
export function keepLinksIn<T extends LinkService>(
  links: T,
  onClicked: () => void,
): T {
  links.externalLinkEnabled = false;
  const add = links.addLinkAttributes.bind(links);
  links.addLinkAttributes = (link, url, newWindow) => {
    add(link, url, newWindow);
    link.onclick = () => {
      onClicked();
      return false;
    };
  };
  return links;
}

/**
 * The viewer's options that never change: forms drawn as the file fills them in, not
 * as fields to type in (typing into one would rewrite the file 600 ms later, reported as
 * ink; final review I6, ruled read-only for now), no ink until I, links found in the
 * text too, and no borders between pages.
 */
export function readerViewerOptions(lib: PdfLib) {
  return {
    annotationMode: lib.AnnotationMode.ENABLE,
    annotationEditorMode: lib.AnnotationEditorType.NONE,
    enableAutoLinking: true,
    removePageBorders: true,
  };
}
