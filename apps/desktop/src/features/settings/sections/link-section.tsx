import type {
  LinkIdentityDto,
  LinkPeerDto,
  LinkStatusDto_Serialize as LinkStatusDto,
} from "../../../bindings";
import { groupedFingerprint } from "../../link/fingerprint";
import { ROW_WORDS, type SectionProps } from "../settings-catalog";
import { NumberRow } from "./number-row";
import { SaveErrorLine } from "./save-error-line";
import { SwitchRow } from "./switch-row";
import { TextRow } from "./terminal-section";

/** Server mode in one line: where this PC can be reached, or why it can't. The viewing
 * PC's name is its own words, set apart (R5). */
function ServeLine({ status }: { status: LinkStatusDto }) {
  if (status.problem !== null) return <>{status.problem}</>;
  const relay = status.relay === null ? "" : ` ${status.relay}.`;
  return (
    <>
      {`On your network as ${status.name} (port ${status.port}).${relay}`}
      {status.viewedBy !== null && (
        <>
          {" Being viewed by "}
          <bdi>{status.viewedBy}</bdi>.
        </>
      )}
    </>
  );
}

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
  status,
}: SectionProps & {
  /** This PC's Link identity; null until it is read. */
  identity: LinkIdentityDto | null;
  /** Why link.key couldn't be read or made. */
  identityProblem: string | null;
  /** The PCs allowed to see and drive this one ([[link.peer]] in state.toml). */
  peers: readonly LinkPeerDto[];
  onForget(id: string): void;
  /** Server mode as it runs now; null until it is read. */
  status?: LinkStatusDto | null;
}) {
  const allowed = peers.filter((p) => p.always);
  const hasLine = status != null && (status.problem !== null || status.serving);
  return (
    <section className="settings-section" aria-labelledby="settings-link">
      <h3 id="settings-link">Link</h3>
      {isShown(ROW_WORDS.linkServe) && (
        <SwitchRow
          settingKey="link.serve"
          label="Server mode"
          help="Other PCs may ask to see and drive this one: on your network, and through the relay when one is set. Each new PC needs your Allow. Windows Firewall may ask the first time."
          isOn={config.link.serve}
          save={save}
          saveError={saveError}
        />
      )}
      {hasLine && status != null && (
        <p className="settings-help" role="status">
          <ServeLine status={status} />
        </p>
      )}
      {isShown(ROW_WORDS.linkRelay) && (
        <TextRow
          settingKey="link.relay"
          label="Relay"
          help="A relay you run connects your PCs when they aren't on one network. End-to-end encrypted: the relay can't see the screen. Empty: this network only."
          value={config.link.relay}
          placeholder="wss://relay.example.net"
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.linkTakeOver) && (
        <SwitchRow
          settingKey="link.take_over"
          label="Let viewers drive this PC"
          help="The viewer's keyboard and mouse work here. Off, a viewer only sees the screen."
          isOn={config.link.take_over}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.linkSecond) && (
        <SwitchRow
          settingKey="link.second"
          label="Show the viewer's pointer as a second cursor"
          help="Not in Files yet: the viewer moves this PC's own pointer."
          isOn={config.link.second}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.linkMark) && (
        <SwitchRow
          settingKey="link.mark"
          label="Let the viewer draw marks on this screen"
          help="Not in Files yet."
          isOn={config.link.mark}
          save={save}
          saveError={saveError}
        />
      )}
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
              {status != null && (
                // With the id in front, the other PC checks this one's key even when
                // it finds it by name: no other PC on the network can stand in (K1).
                <p className="settings-help settings-help-tight">
                  Another PC on your network opens this one as{" "}
                  <span className="settings-path">{`${identity.id}@${status.name}`}</span>
                  .
                </p>
              )}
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
                  {/* The name that PC gave itself, set apart (K12). */}
                  <bdi>{peer.name}</bdi>{" "}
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
          help="This PC's screens go black while another PC views it; the viewer still sees the desktop. Ctrl+Alt+Del, then Cancel, gives this PC back its screen and keyboard for the rest of the session. Needs Windows 10 2004 or later."
          isOn={config.blank.while_viewing}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.blankIgnoreInput) && (
        <SwitchRow
          settingKey="blank.ignore_input"
          label="Also ignore this PC's keyboard and mouse"
          help="While blanked, only the viewer drives this PC. Ctrl+Alt+Del on this PC's keyboard still works, and gives it back."
          isOn={config.blank.ignore_input}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.awakeHours) && (
        <NumberRow
          settingKey="awake.hours"
          label="Keep awake lasts"
          unit="hours"
          help="How long the tray's Keep awake keeps this PC from sleeping, up to a week. 0: until turned off."
          value={config.awake.hours}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.awakeWithServer) && (
        <SwitchRow
          settingKey="awake.with_server"
          label="Keep this PC awake while server mode is on"
          help="So another PC can reach it at any time. The tray's helper holds it while Files runs with server mode on."
          isOn={config.awake.with_server}
          save={save}
          saveError={saveError}
        />
      )}
    </section>
  );
}
