import { useEffect, useState } from "react";
import { commands, type TakeoverState_Serialize } from "../../../bindings";
import { ROW_WORDS, type SectionProps } from "../settings-catalog";
import { describeTakeover } from "../takeover-lines";

const WIN_E_CHOICES = [
  { opensFiles: false, label: "Explorer" },
  { opensFiles: true, label: "Files" },
] as const;

/**
 * Windows: Files in File Explorer's place, opt-in (DESIGN FR-1, B-4). The switches show
 * what the registry holds, not config.toml, so a refused change never looks done.
 */
export function WindowsSection({ isShown }: Pick<SectionProps, "isShown">) {
  const [state, setState] = useState<TakeoverState_Serialize | null>(null);
  const [isLinksOn, setIsLinksOn] = useState(false);
  const [isPictureApp, setIsPictureApp] = useState(false);
  const [isPdfApp, setIsPdfApp] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [isBusy, setIsBusy] = useState(false);

  useEffect(() => {
    void commands.takeoverStatus().then(setState);
    void commands.linksRegistered().then(setIsLinksOn);
    void commands.viewerDefaultApp().then(setIsPictureApp);
    void commands.pdfAppOffered().then(setIsPdfApp);
  }, []);

  if (state === null) return null;

  const change = async (next: TakeoverState_Serialize) => {
    setIsBusy(true);
    setError(null);
    const result = await commands.takeoverSet(next);
    if (result.status === "ok") setState(result.data);
    else setError(result.error.message);
    setIsBusy(false);
  };

  const changeLinks = async (on: boolean) => {
    setIsBusy(true);
    setError(null);
    const result = await commands.linksRegister(on);
    if (result.status === "ok") setIsLinksOn(result.data);
    else setError(result.error.message);
    setIsBusy(false);
  };

  const changePictureApp = async (on: boolean) => {
    setIsBusy(true);
    setError(null);
    const result = await commands.viewerSetDefaultApp(on);
    if (result.status === "ok") setIsPictureApp(result.data);
    else setError(result.error.message);
    setIsBusy(false);
  };

  const changePdfApp = async (on: boolean) => {
    setIsBusy(true);
    setError(null);
    const result = await commands.pdfAppOffer(on);
    if (result.status === "ok") setIsPdfApp(result.data);
    else setError(result.error.message);
    setIsBusy(false);
  };

  const restart = async () => {
    setIsBusy(true);
    setError(null);
    const result = await commands.explorerRestart();
    if (result.status === "error") setError(result.error.message);
    setState(await commands.takeoverStatus());
    setIsBusy(false);
  };

  const lines = describeTakeover(state);
  return (
    <section className="settings-section" aria-labelledby="settings-windows">
      <h3 id="settings-windows">Windows</h3>
      {isShown(ROW_WORDS.explorerFolders) && (
        <div className="settings-row">
          <label className="settings-choice">
            <input
              type="checkbox"
              checked={state.folders}
              disabled={isBusy}
              aria-describedby="settings-help-explorer-folders"
              onChange={(e) =>
                void change({ ...state, folders: e.target.checked })
              }
            />
            Open folders in Files
          </label>
          <p
            id="settings-help-explorer-folders"
            className="settings-help settings-help-tight"
          >
            Folders you open outside Files, such as on the desktop, open in
            Files instead of File Explorer. This PC, Control Panel and other
            Windows places still open in Explorer.
          </p>
        </div>
      )}
      {isShown(ROW_WORDS.winE) && (
        <fieldset className="settings-row" disabled={isBusy}>
          <legend>Win+E opens</legend>
          <div className="settings-choices">
            {WIN_E_CHOICES.map((choice) => (
              <label key={choice.label} className="settings-choice">
                <input
                  type="radio"
                  name="explorer.win_e_opens"
                  checked={state.winE === choice.opensFiles}
                  onChange={() =>
                    void change({
                      ...state,
                      winE: choice.opensFiles,
                      trayHoldsWinE: choice.opensFiles && state.trayHoldsWinE,
                    })
                  }
                />
                {choice.label}
              </label>
            ))}
          </div>
          <p className="settings-help">
            Files opens at your home folder, or at the folder set as
            win_e_folder in config.toml.
          </p>
        </fieldset>
      )}
      {isShown(ROW_WORDS.trayWinE) && (
        <div className="settings-row">
          <label className="settings-choice">
            <input
              type="checkbox"
              checked={state.trayHoldsWinE}
              disabled={isBusy || !state.winE}
              aria-describedby="settings-help-explorer-tray"
              onChange={(e) =>
                void change({ ...state, trayHoldsWinE: e.target.checked })
              }
            />
            Hold Win+E in the tray
          </label>
          <p
            id="settings-help-explorer-tray"
            className="settings-help settings-help-tight"
          >
            Win+E opens Files at once, with no new program starting. Needs Win+E
            to open Files, and works once File Explorer restarts.
          </p>
        </div>
      )}
      {isShown(ROW_WORDS.links) && (
        <div className="settings-row">
          <label className="settings-choice">
            <input
              type="checkbox"
              checked={isLinksOn}
              disabled={isBusy}
              aria-describedby="settings-help-files-links"
              onChange={(e) => void changeLinks(e.target.checked)}
            />
            Register Files links
          </label>
          <p
            id="settings-help-files-links"
            className="settings-help settings-help-tight"
          >
            Lets web pages and other apps open Files with files-app:// links,
            such as files-app://settings, and pictures with files.viewer: links.
            Links that would change something ask you first.
          </p>
        </div>
      )}
      {isShown(ROW_WORDS.pictureApp) && (
        <div className="settings-row">
          <label className="settings-choice">
            <input
              type="checkbox"
              checked={isPictureApp}
              disabled={isBusy}
              aria-describedby="settings-help-picture-app"
              onChange={(e) => void changePictureApp(e.target.checked)}
            />
            Open pictures in Files' viewer
          </label>
          <p
            id="settings-help-picture-app"
            className="settings-help settings-help-tight"
          >
            Offers Files to Windows for pictures and opens Default apps, where
            you choose Files for the kinds you want. Only you can make Files the
            default; turning this off takes the offer back.
          </p>
        </div>
      )}
      {isShown(ROW_WORDS.pdfApp) && (
        <div className="settings-row">
          <label className="settings-choice">
            <input
              type="checkbox"
              checked={isPdfApp}
              disabled={isBusy}
              aria-describedby="settings-help-pdf-app"
              onChange={(e) => void changePdfApp(e.target.checked)}
            />
            Offer Files for PDFs
          </label>
          <p
            id="settings-help-pdf-app"
            className="settings-help settings-help-tight"
          >
            Adds Files to Open with for PDFs, and to the kinds Default apps can
            give it. Only you can make Files the default; turning this off takes
            the offer back.
          </p>
        </div>
      )}
      {isShown(ROW_WORDS.restartExplorer) && (
        <div className="settings-row">
          <button
            type="button"
            className="button"
            disabled={isBusy}
            onClick={() => void restart()}
          >
            Restart File Explorer (closes its windows)
          </button>
        </div>
      )}
      {lines.length > 0 && (
        <div role="status">
          {lines.map((line) => (
            <p key={line} className="settings-text">
              {line}
            </p>
          ))}
        </div>
      )}
      {error !== null && (
        <p className="settings-error" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
