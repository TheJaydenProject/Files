import { getCurrentWindow } from "@tauri-apps/api/window";

let label: string | null = null;

/** This window's label ("main", "files-2"): Rust names a window's tabs by it. */
export function windowLabel(): string {
  label ??= getCurrentWindow().label;
  return label;
}
