// pdf.js for the tests, which run under bun: its build for Node.js, its worker in the
// same thread, and its font and CMap data read from node_modules.
import { dirname } from "node:path";
import * as pdfjs from "pdfjs-dist/legacy/build/pdf.mjs";
import type { PdfAssets } from "./pdf-load";

const root = dirname(
  Bun.resolveSync("pdfjs-dist/package.json", import.meta.dir),
)
  .split("\\")
  .join("/");

pdfjs.GlobalWorkerOptions.workerSrc = `${root}/legacy/build/pdf.worker.mjs`;

export const testAssets: PdfAssets = {
  cMapUrl: `${root}/cmaps/`,
  standardFontDataUrl: `${root}/standard_fonts/`,
  wasmUrl: `${root}/wasm/`,
  iccUrl: `${root}/iccs/`,
};

export { pdfjs };
