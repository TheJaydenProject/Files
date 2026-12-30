import { useEffect, useRef, useState } from "react";
import {
  commands,
  events,
  type LinkIdentityDto,
  type LinkPeerDto,
  type LinkStatusDto_Serialize as LinkStatusDto,
  type SettingsDto_Serialize,
  type SettingValue,
} from "../../bindings";
import type { Keymap } from "../../commands/keymap";
import { listCommands } from "../../commands/registry";
import { useModalDialog } from "../../components/use-modal-dialog";
import { describeProblem } from "./problems";
import { CapturesSection } from "./sections/captures-section";
import { FoldersSection } from "./sections/folders-section";
import { GitSection } from "./sections/git-section";
import { LinkSection } from "./sections/link-section";
import { LookSection } from "./sections/look-section";
import { CopyingSection, RemoteSection } from "./sections/remote-section";
import { SearchSection } from "./sections/search-section";
import { SettingsFileSection } from "./sections/settings-file-section";
import { TerminalSection } from "./sections/terminal-section";
import { WindowSection } from "./sections/window-section";
import { WindowsSection } from "./sections/windows-section";
import {
  ROW_WORDS,
  type SaveError,
  SECTION_ROWS,
  type SectionProps,
} from "./settings-catalog";
import { filterShortcutRows, shortcutRows } from "./shortcuts-model";
import { ShortcutsPage } from "./shortcuts-page";
import "./settings-window.css";

interface SettingsWindowProps {
  settings: SettingsDto_Serialize | null;
  keymap: Keymap;
  /** Keys that lost to another command, already in words (DESIGN B-7). */
  conflicts: readonly string[];
  /** "keys" opens at the Keyboard shortcuts page, with its filter focused; "link" at
   * the Link section. */
  startAt: "keys" | "link" | null;
  onSaved(next: SettingsDto_Serialize): void;
  onOpenFolder(): void;
  onClose(): void;
}

/**
 * The settings overlay (DESIGN Part II, "The Settings window"): a "Find a setting" box
 * over sections stacked in Part II's order. Sections whose feature isn't built yet
 * aren't shown.
 */
export function SettingsWindow({
  settings,
  keymap,
  conflicts,
  startAt,
  onSaved,
  onOpenFolder,
  onClose,
}: SettingsWindowProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const findRef = useRef<HTMLInputElement>(null);
  const keysFindRef = useRef<HTMLInputElement>(null);
  const [filter, setFilter] = useState("");
  const [saveError, setSaveError] = useState<SaveError | null>(null);
  const [linkIdentity, setLinkIdentity] = useState<LinkIdentityDto | null>(
    null,
  );
  const [linkProblem, setLinkProblem] = useState<string | null>(null);
  const [linkPeers, setLinkPeers] = useState<LinkPeerDto[]>([]);
  const [linkStatus, setLinkStatus] = useState<LinkStatusDto | null>(null);

  useModalDialog(dialogRef, startAt === "keys" ? keysFindRef : findRef);

  // Opened at Link (the tray's "Link settings…"): the Link section is scrolled to.
  useEffect(() => {
    if (startAt !== "link") return;
    dialogRef.current
      ?.querySelector("#settings-link")
      ?.scrollIntoView({ block: "start" });
  }, [startAt]);

  // Settings, Link shows this PC's fingerprint (link.key is made the first time), the PCs
  // allowed without asking, and server mode as it runs.
  useEffect(() => {
    void commands.linkIdentity().then((result) => {
      if (result.status === "ok") setLinkIdentity(result.data);
      else setLinkProblem(result.error.message);
    });
    const refresh = () => {
      void commands.linkPeers().then(setLinkPeers);
      void commands.linkStatus().then(setLinkStatus);
    };
    refresh();
    const unlisten = events.linkChanged.listen(refresh);
    return () => {
      void unlisten.then((stop) => stop());
    };
  }, []);

  const forgetPeer = async (id: string) => {
    setSaveError(null);
    const result = await commands.linkPeerForget({ id });
    if (result.status === "ok") setLinkPeers(result.data);
    else setSaveError({ key: "link.peer", message: result.error.message });
  };

  const save = async (key: string, value: SettingValue) => {
    setSaveError(null);
    const result = await commands.settingsSet({ key, value });
    if (result.status === "ok") onSaved(result.data);
    else setSaveError({ key, message: result.error.message });
  };

  // The Captures folder dialog shows its own refusal, so it gets the words back.
  const saveCapturesFolder = async (folder: string) => {
    const result = await commands.settingsSet({
      key: "captures.folder",
      value: { kind: "str", value: folder },
    });
    if (result.status === "error") return result.error.message;
    onSaved(result.data);
    return null;
  };

  const q = filter.trim().toLowerCase();
  const isShown = (words: readonly string[]) =>
    q === "" || words.some((w) => w.toLowerCase().includes(q));
  const config = settings?.config ?? null;
  const shortcuts = shortcutRows(listCommands(), keymap, config?.keys ?? {});
  // "Find a setting" finds commands too; naming the page itself shows all of them.
  const keyRows = isShown(ROW_WORDS.keys)
    ? shortcuts
    : filterShortcutRows(shortcuts, q);
  const shows = {
    look: SECTION_ROWS.look.some(isShown),
    folders: SECTION_ROWS.folders.some(isShown),
    window: SECTION_ROWS.window.some(isShown),
    keys: keyRows.length > 0,
    file: isShown(ROW_WORDS.file),
    captures: SECTION_ROWS.captures.some(isShown),
    terminal: SECTION_ROWS.terminal.some(isShown),
    windows: SECTION_ROWS.windows.some(isShown),
    git: SECTION_ROWS.git.some(isShown),
    link: SECTION_ROWS.link.some(isShown),
    search: SECTION_ROWS.search.some(isShown),
    copying: SECTION_ROWS.copying.some(isShown),
    remote: SECTION_ROWS.remote.some(isShown),
  };
  const sectionProps: SectionProps | null =
    config === null
      ? null
      : {
          config,
          isShown,
          save: (key, value) => void save(key, value),
          saveError,
        };
  const problems = settings?.problems ?? [];
  const notes = settings?.notes ?? [];

  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: the click is on the backdrop; keyboard users close with Esc or the Close button.
    <dialog
      ref={dialogRef}
      className="settings"
      aria-labelledby="settings-title"
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onClick={(e) => {
        if (e.target === dialogRef.current) onClose();
      }}
    >
      <header className="settings-header">
        <h2 id="settings-title">Settings</h2>
        <button type="button" className="button" onClick={onClose}>
          Close
        </button>
      </header>
      <label className="settings-find">
        <span>Find a setting</span>
        <input
          ref={findRef}
          type="search"
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
          spellCheck={false}
          autoComplete="off"
        />
      </label>
      {(problems.length > 0 ||
        keymap.invalid.length > 0 ||
        conflicts.length > 0) && (
        <div className="settings-problems" role="alert">
          {problems.map((p) => (
            <p key={`${p.file}:${p.line}:${p.column}`}>
              {describeProblem(p)}. Files keeps the last good settings until the
              file is fixed.
            </p>
          ))}
          {keymap.invalid.map((k) => (
            <p key={`${k.id}:${k.keys}`}>
              In [keys], "{k.keys}" for {k.id} does nothing: {k.message}
            </p>
          ))}
          {conflicts.map((text) => (
            <p key={text}>{text}</p>
          ))}
        </div>
      )}
      {notes.length > 0 && (
        <div className="settings-notes" role="status">
          {notes.map((n) => (
            <p key={`${n.line}:${n.column}:${n.message}`}>
              {describeProblem(n)}.
            </p>
          ))}
        </div>
      )}
      {sectionProps !== null && shows.look && <LookSection {...sectionProps} />}
      {sectionProps !== null && shows.folders && (
        <FoldersSection {...sectionProps} />
      )}
      {sectionProps !== null && shows.window && (
        <WindowSection {...sectionProps} />
      )}
      {shows.keys && (
        <ShortcutsPage rows={keyRows} findRef={keysFindRef} onSaved={onSaved} />
      )}
      {settings !== null && shows.file && (
        <SettingsFileSection file={settings.file} onOpenFolder={onOpenFolder} />
      )}
      {sectionProps !== null && shows.captures && (
        <CapturesSection {...sectionProps} saveFolder={saveCapturesFolder} />
      )}
      {sectionProps !== null && shows.terminal && (
        <TerminalSection {...sectionProps} />
      )}
      {shows.windows && (
        <WindowsSection isShown={isShown} section={sectionProps} />
      )}
      {sectionProps !== null && shows.git && <GitSection {...sectionProps} />}
      {sectionProps !== null && shows.link && (
        <LinkSection
          {...sectionProps}
          identity={linkIdentity}
          identityProblem={linkProblem}
          peers={linkPeers}
          onForget={(id) => void forgetPeer(id)}
          status={linkStatus}
        />
      )}
      {sectionProps !== null && shows.search && (
        <SearchSection {...sectionProps} />
      )}
      {sectionProps !== null && shows.copying && (
        <CopyingSection {...sectionProps} />
      )}
      {sectionProps !== null && shows.remote && (
        <RemoteSection {...sectionProps} />
      )}
      {!Object.values(shows).some(Boolean) && (
        <p className="settings-empty" role="status">
          No setting matches "{filter.trim()}".
        </p>
      )}
    </dialog>
  );
}
