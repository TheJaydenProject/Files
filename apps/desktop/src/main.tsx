import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./app";
import { registerAppCommands } from "./commands/app-commands";
import { setOverlay } from "./overlay";
import "./styles/tokens.css";
import "./app.css";

registerAppCommands({
  palette: () => setOverlay("palette"),
  settings: () => setOverlay("settings"),
});

const root = document.getElementById("root");
if (!root) throw new Error("index.html has no #root element");

createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
