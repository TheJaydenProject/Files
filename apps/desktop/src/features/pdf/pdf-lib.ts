// pdf.js in the window (DESIGN D-19): its worker, the data it reads at run time (served
// from /pdfjs/ by the build), and its viewer component, which reads the library from
// `globalThis.pdfjsLib` as it loads, so it's imported only once that is set.
import * as pdfjs from "pdfjs-dist";
import workerSrc from "pdfjs-dist/build/pdf.worker.min.mjs?url";
import type { PdfAssets } from "./pdf-load";

pdfjs.GlobalWorkerOptions.workerSrc = workerSrc;
(globalThis as { pdfjsLib?: unknown }).pdfjsLib = pdfjs;

export const pdfAssets: PdfAssets = {
  cMapUrl: "/pdfjs/cmaps/",
  standardFontDataUrl: "/pdfjs/standard_fonts/",
  wasmUrl: "/pdfjs/wasm/",
  iccUrl: "/pdfjs/iccs/",
};

/** The viewer component: page views, the text layer, find and the ink editor. */
export const loadViewerLib = () => import("pdfjs-dist/web/pdf_viewer.mjs");

export { pdfjs };
