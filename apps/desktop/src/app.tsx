import { useEffect, useState, useSyncExternalStore } from "react";
import {
  commands,
  events,
  type SettingsDto_Serialize,
  type Theme,
} from "./bindings";
import { createDispatcher } from "./commands/dispatcher";
import { buildKeymap } from "./commands/keymap";
import {
  type Ctx,
  getCommand,
  listCommands,
  titleOf,
} from "./commands/registry";
import { KeysHint } from "./components/keys-hint";
import { Palette } from "./features/palette/palette";
import type { PaletteItem } from "./features/palette/palette-model";
import {
  describeConflict,
  describeProblem,
} from "./features/settings/problems";
import { SettingsWindow } from "./features/settings/settings-window";
import { getOverlay, setOverlay, subscribeOverlay } from "./overlay";

const darkQuery = window.matchMedia("(prefers-color-scheme: dark)");
const CTX: Ctx = { area: "main" };
const RECENT_LIMIT = 8;
/** Input types where a key press is typing, not a command. */
const TEXT_INPUTS = new Set([
  "text",
  "search",
  "url",
  "email",
  "password",
  "number",
  "tel",
]);

function applyTheme(theme: Theme): void {
  const isDark = theme === "system" ? darkQuery.matches : theme === "dark";
  document.documentElement.dataset.theme = isDark ? "dark" : "light";
}

function isTextField(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable || target instanceof HTMLTextAreaElement)
    return true;
  return target instanceof HTMLInputElement && TEXT_INPUTS.has(target.type);
}

function commandTitle(id: string): string {
  const command = getCommand(id);
  return command === undefined ? id : titleOf(command, CTX);
}

function runCommand(id: string): void {
  const command = getCommand(id);
  if (command === undefined) return;
  (async () => command.run(CTX))().catch((e: unknown) => {
    console.error(`Command ${id} failed:`, e);
  });
}

export function App() {
  const [settings, setSettings] = useState<SettingsDto_Serialize | null>(null);
  const [recent, setRecent] = useState<string[]>([]);
  const overlay = useSyncExternalStore(subscribeOverlay, getOverlay);

  useEffect(() => {
    let isDisposed = false;
    void commands.settingsGet().then((result) => {
      if (isDisposed) return;
      if (result.status === "ok") setSettings(result.data);
      else console.error(`Settings didn't load: ${result.error.message}`);
    });
    const unlisten = events.settingsChanged.listen((event) =>
      setSettings(event.payload.settings),
    );
    return () => {
      isDisposed = true;
      void unlisten.then((stop) => stop());
    };
  }, []);

  // Until the settings arrive, keep the theme the window opened with (window.rs).
  const theme = settings?.config.look.theme;
  useEffect(() => {
    if (theme === undefined) return;
    applyTheme(theme);
    if (theme !== "system") return;
    // "Follow Windows" tracks Windows while Files runs.
    const onChange = () => applyTheme("system");
    darkQuery.addEventListener("change", onChange);
    return () => darkQuery.removeEventListener("change", onChange);
  }, [theme]);

  const keymap = buildKeymap(listCommands(), settings?.config.keys ?? {});

  useEffect(() => {
    const dispatcher = createDispatcher(keymap, runCommand);
    const onKeyDown = (e: KeyboardEvent) => {
      // Behind an open overlay only the commands that work while typing apply.
      const inField = getOverlay() !== null || isTextField(e.target);
      if (dispatcher.handle(e, "main", inField)) e.preventDefault();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [keymap]);

  const items: PaletteItem[] = listCommands()
    .filter((c) => c.when?.(CTX) ?? true)
    .map((c) => ({
      id: c.id,
      title: titleOf(c, CTX),
      keys: keymap.keysFor(c.id).join(", "),
      lit: c.lit?.(CTX),
    }));
  // A command in several areas records the same conflict once per area.
  const conflicts = [
    ...new Set(keymap.conflicts.map((c) => describeConflict(c, commandTitle))),
  ];
  const paletteKeys = keymap.keysFor("palette.open");
  const settingsKeys = keymap.keysFor("settings.open");
  const problems = settings?.problems ?? [];

  return (
    <>
      <main className="app">
        <h1>Files</h1>
        {paletteKeys.length > 0 && (
          <p className="app-hint">
            <KeysHint keys={paletteKeys} /> opens the command palette
          </p>
        )}
        {settingsKeys.length > 0 && (
          <p className="app-hint">
            <KeysHint keys={settingsKeys} /> opens settings
          </p>
        )}
        {problems.map((p) => (
          <p
            key={`${p.file}:${p.line}:${p.column}`}
            className="app-problem"
            role="status"
          >
            {describeProblem(p)}. Files keeps the last good settings until it's
            fixed.
          </p>
        ))}
        {(settings?.notes ?? []).map((n) => (
          <p
            key={`${n.line}:${n.column}:${n.message}`}
            className="app-note"
            role="status"
          >
            {describeProblem(n)}.
          </p>
        ))}
      </main>
      {overlay === "palette" && (
        <Palette
          items={items}
          recent={recent}
          onRun={(id) => {
            setOverlay(null);
            setRecent((r) =>
              [id, ...r.filter((x) => x !== id)].slice(0, RECENT_LIMIT),
            );
            runCommand(id);
          }}
          onClose={() => setOverlay(null)}
        />
      )}
      {overlay === "settings" && (
        <SettingsWindow
          settings={settings}
          invalidKeys={keymap.invalid}
          conflicts={conflicts}
          onSaved={setSettings}
          onClose={() => setOverlay(null)}
        />
      )}
    </>
  );
}
