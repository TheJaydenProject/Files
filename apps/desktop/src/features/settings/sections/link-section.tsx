import type { LinkIdentityDto, LinkPeerDto } from "../../../bindings";
import { groupedFingerprint } from "../../link/fingerprint";
import { ROW_WORDS, type SectionProps } from "../settings-catalog";
import { SaveErrorLine } from "./save-error-line";
import { SwitchRow } from "./switch-row";

/** Link (DESIGN Part II, "The Settings window"): this PC's key and fingerprint, and what
 * happens to this PC's screen while someone views it. */
export function LinkSection({
  config,
  isShown,
  save,
  saveError,
  identity,
  identityProblem,
  peers,
  onForget,
}: SectionProps & {
  /** This PC's Link identity; null until it is read. */
  identity: LinkIdentityDto | null;
  /** Why link.key couldn't be read or made. */
  identityProblem: string | null;
  /** The PCs allowed to see and drive this one ([[link.peer]] in state.toml). */
  peers: readonly LinkPeerDto[];
  onForget(id: string): void;
}) {
  const allowed = peers.filter((p) => p.always);
  return (
    <section className="settings-section" aria-labelledby="settings-link">
      <h3 id="settings-link">Link</h3>
      {isShown(ROW_WORDS.linkKey) && (
        <div className="settings-row">
          <p className="settings-text">This PC's Link key</p>
          {identity !== null && (
            <>
              <p className="settings-help settings-help-tight">
                Fingerprint{" "}
                <span className="settings-path">
                  {groupedFingerprint(identity.fingerprint)}
                </span>
                . Another PC opens this one by its id{" "}
                <span className="settings-path">{identity.id}</span>, and the
                first time it asks, this PC shows its fingerprint to compare.
              </p>
              <p className="settings-path">{identity.keyPath}</p>
            </>
          )}
          {identityProblem !== null && (
            <p className="settings-help" role="alert">
              The Link key couldn't be read: {identityProblem}
            </p>
          )}
        </div>
      )}
      {isShown(ROW_WORDS.linkPeers) && (
        <div className="settings-row">
          <p className="settings-text">Allowed without asking</p>
          {allowed.length === 0 ? (
            <p className="settings-help settings-help-tight">
              No PC sees and drives this one without asking.
            </p>
          ) : (
            <ul className="settings-list">
              {allowed.map((peer) => (
                <li key={peer.id}>
                  <span>{peer.name}</span>{" "}
                  <span className="settings-path">
                    {groupedFingerprint(peer.fingerprint)}
                  </span>{" "}
                  <button
                    type="button"
                    className="button"
                    aria-label={`Forget ${peer.name}: it is asked again next time`}
                    onClick={() => onForget(peer.id)}
                  >
                    Forget
                  </button>
                </li>
              ))}
            </ul>
          )}
          <SaveErrorLine
            error={saveError}
            settingKey="link.peer"
            what="Forget"
          />
        </div>
      )}
      {isShown(ROW_WORDS.blankWhileViewing) && (
        <SwitchRow
          settingKey="blank.while_viewing"
          label="Blank while someone is viewing"
          help="This PC's screens go black while another PC views it; the viewer still sees the desktop. Needs Windows 10 2004 or later."
          isOn={config.blank.while_viewing}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.blankIgnoreInput) && (
        <SwitchRow
          settingKey="blank.ignore_input"
          label="Also ignore this PC's keyboard and mouse"
          help="While blanked, only the viewer drives this PC. Ctrl+Alt+Del on this PC's keyboard still works."
          isOn={config.blank.ignore_input}
          save={save}
          saveError={saveError}
        />
      )}
    </section>
  );
}
