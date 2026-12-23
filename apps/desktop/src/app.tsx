import { useEffect } from "react";
import { commands, events, type Theme } from "./bindings";

const darkQuery = window.matchMedia("(prefers-color-scheme: dark)");

function applyTheme(theme: Theme): void {
  const isDark = theme === "system" ? darkQuery.matches : theme === "dark";
  document.documentElement.dataset.theme = isDark ? "dark" : "light";
}

export function App() {
  useEffect(() => {
    let theme: Theme = "dark";
    let isDisposed = false;
    const show = (next: Theme) => {
      theme = next;
      applyTheme(next);
    };
    // "system" follows Windows while Files runs.
    const onSystemChange = () => {
      if (theme === "system") applyTheme(theme);
    };
    darkQuery.addEventListener("change", onSystemChange);
    void commands.settingsGet().then((result) => {
      if (!isDisposed && result.status === "ok") {
        show(result.data.config.look.theme);
      }
    });
    const unlisten = events.settingsChanged.listen((event) =>
      show(event.payload.settings.config.look.theme),
    );
    return () => {
      isDisposed = true;
      darkQuery.removeEventListener("change", onSystemChange);
      void unlisten.then((stop) => stop());
    };
  }, []);

  return <main className="app" />;
}
