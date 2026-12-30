import {
  cpSync,
  createReadStream,
  existsSync,
  readdirSync,
  statSync,
} from "node:fs";
import { createRequire } from "node:module";
import { dirname, extname, join, relative, resolve } from "node:path";
import babel from "@rolldown/plugin-babel";
import react, { reactCompilerPreset } from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";

/** pdf.js's run-time data: CMaps, the standard fonts, its image decoders, ICC profiles. */
const PDFJS_FOLDERS = ["cmaps", "standard_fonts", "wasm", "iccs"];

/** Of pdf.js's wasm folder, the decoders and their licences: no scripting engine. */
function isPdfjsAsset(folder: string, name: string): boolean {
  if (folder !== "wasm") return true;
  if (name.includes("quickjs")) return false;
  return name.endsWith(".wasm") || name.startsWith("LICENSE");
}

const MIME: Record<string, string> = {
  ".bcmap": "application/octet-stream",
  ".pfb": "application/octet-stream",
  ".ttf": "font/ttf",
  ".wasm": "application/wasm",
  ".icc": "application/vnd.iccprofile",
};

/**
 * Serves pdf.js's run-time data at /pdfjs/ while developing and copies it into the
 * build, so the PDF reader reads it from the app's own origin.
 */
function pdfjsAssets(): Plugin {
  const root = dirname(
    createRequire(import.meta.url).resolve("pdfjs-dist/package.json"),
  );
  return {
    name: "files-pdfjs-assets",
    configureServer(server) {
      server.middlewares.use("/pdfjs/", (request, response, next) => {
        let wanted: string;
        try {
          wanted = decodeURIComponent((request.url ?? "").split("?")[0] ?? "");
        } catch {
          next();
          return;
        }
        const file = resolve(root, `.${wanted}`);
        const inside = relative(root, file).split(/[\\/]/);
        const folder = inside[0] ?? "";
        if (
          !PDFJS_FOLDERS.includes(folder) ||
          !isPdfjsAsset(folder, inside.at(-1) ?? "") ||
          !existsSync(file) ||
          !statSync(file).isFile()
        ) {
          next();
          return;
        }
        response.setHeader(
          "Content-Type",
          MIME[extname(file)] ?? "application/octet-stream",
        );
        createReadStream(file).pipe(response);
      });
    },
    writeBundle(options) {
      const out = options.dir ?? "dist";
      for (const folder of PDFJS_FOLDERS) {
        for (const name of readdirSync(join(root, folder))) {
          if (!isPdfjsAsset(folder, name)) continue;
          cpSync(join(root, folder, name), join(out, "pdfjs", folder, name));
        }
      }
    },
  };
}

// The React Compiler runs as the stable Babel plugin (babel-plugin-react-compiler);
// plugin-react 6 hands Babel work to @rolldown/plugin-babel.
export default defineConfig({
  plugins: [
    react(),
    babel({ presets: [reactCompilerPreset()] }),
    pdfjsAssets(),
  ],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    // The Rust side rebuilds itself; don't reload the page for its files.
    watch: { ignored: ["**/src-tauri/**"] },
  },
  build: { target: "chrome130" },
});
