import { registerCommand } from "./registry";

/** The active pane's preview panel, which these commands show and steer. */
export interface PreviewControls {
  isShown(): boolean;
  toggle(): void;
  zoom(way: "in" | "out"): void;
  fit(): void;
  actualSize(): void;
  /** Reads the previewed file again. */
  reload(): void;
}

/**
 * The preview panel (DESIGN Part II: `F12` shows the file under the cursor beside the
 * pane) and its palette commands: zoom in and out, fit, actual size, and "Show the
 * previewed file again".
 */
export function registerPreviewCommands(controls: PreviewControls): void {
  registerCommand({
    id: "frame.toggle-preview",
    on: "tab",
    areas: ["main"],
    title: "Show or hide the preview",
    keys: ["F12"],
    menus: [{ area: "view", group: "preview", order: 90 }],
    lit: () => controls.isShown(),
    run: () => controls.toggle(),
  });
  const own = (id: string, title: string, run: () => void) =>
    registerCommand({
      id,
      on: "tab",
      areas: ["main"],
      title,
      when: () => controls.isShown(),
      run,
    });
  own("preview.zoom-in", "Zoom the preview in", () => controls.zoom("in"));
  own("preview.zoom-out", "Zoom the preview out", () => controls.zoom("out"));
  own("preview.fit", "Fit the preview", () => controls.fit());
  own("preview.actual-size", "Preview at actual size", () =>
    controls.actualSize(),
  );
  own("preview.reload", "Show the previewed file again", () =>
    controls.reload(),
  );
}
