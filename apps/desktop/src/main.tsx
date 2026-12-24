import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./app";
import { registerAppCommands } from "./commands/app-commands";
import { registerNavCommands } from "./commands/nav-commands";
import { paneControls } from "./features/panes/active-pane";
import { setOverlay } from "./overlay";
import "./styles/tokens.css";
import "./app.css";

registerAppCommands({
  palette: () => setOverlay("palette"),
  settings: () => setOverlay("settings"),
});
registerNavCommands(paneControls);

const root = document.getElementById("root");
if (!root) throw new Error("index.html has no #root element");

createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
