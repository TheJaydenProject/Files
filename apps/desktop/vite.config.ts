import babel from "@rolldown/plugin-babel";
import react, { reactCompilerPreset } from "@vitejs/plugin-react";
import { defineConfig } from "vite";

// The React Compiler runs as the stable Babel plugin (babel-plugin-react-compiler);
// plugin-react 6 hands Babel work to @rolldown/plugin-babel.
export default defineConfig({
  plugins: [react(), babel({ presets: [reactCompilerPreset()] })],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    // The Rust side rebuilds itself; don't reload the page for its files.
    watch: { ignored: ["**/src-tauri/**"] },
  },
  build: { target: "chrome130" },
});
