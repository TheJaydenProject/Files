import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { events, type MaxButtonLook } from "../../bindings";

/**
 * The titlebar's feed of its window's state, which Rust sends to that window: the
 * maximize button's look (Windows owns the mouse there, for Snap Layouts) and whether
 * the window is maximized. Heard through this window: a plain listen hears every
 * window's, as Tauri hands an event to each listener for any target. The function
 * returned stops listening.
 */
export function listenToWindowState(on: {
  look(look: MaxButtonLook): void;
  maximized(isMaximized: boolean): void;
}): () => void {
  const here = getCurrentWebviewWindow();
  const listening = [
    events.windowButtonState(here).listen((e) => on.look(e.payload.look)),
    events
      .windowStateChanged(here)
      .listen((e) => on.maximized(e.payload.maximized)),
  ];
  return () => {
    for (const stop of listening) void stop.then((f) => f());
  };
}
