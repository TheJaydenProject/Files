import {
  LINK_CHOICES,
  ROW_WORDS,
  type SectionProps,
} from "../settings-catalog";
import { NumberRow } from "./number-row";
import { SaveErrorLine } from "./save-error-line";
import { SwitchRow } from "./switch-row";

/** Copying: what a copy between places does with links (Part II's catalog). */
export function CopyingSection({
  config,
  isShown,
  save,
  saveError,
}: SectionProps) {
  if (!isShown(ROW_WORDS.copyingLinks)) return null;
  return (
    <section className="settings-section" aria-labelledby="settings-copying">
      <h3 id="settings-copying">Copying</h3>
      <fieldset className="settings-row">
        <legend>
          Links when copying between places (such as from a server to this PC)
        </legend>
        <div className="settings-choices">
          {LINK_CHOICES.map((c) => (
            <label key={c.value} className="settings-choice">
              <input
                type="radio"
                name="copying.links"
                value={c.value}
                checked={config.copying.links === c.value}
                onChange={() =>
                  save("copying.links", { kind: "str", value: c.value })
                }
              />
              {c.label}
            </label>
          ))}
        </div>
        <p className="settings-help">
          Copies within this PC keep making links as they always have.
        </p>
        <SaveErrorLine
          error={saveError}
          settingKey="copying.links"
          what="Links when copying"
        />
      </fieldset>
    </section>
  );
}

/** Remote files: the listing cache and the cache of remote files (Part II's catalog). */
export function RemoteSection({
  config,
  isShown,
  save,
  saveError,
}: SectionProps) {
  const { cache } = config;
  const rows = { save, saveError };
  return (
    <section className="settings-section" aria-labelledby="settings-remote">
      <h3 id="settings-remote">Remote files</h3>
      {isShown(ROW_WORDS.netCache) && (
        <SwitchRow
          settingKey="net.cache"
          label="Keep the last listing of each remote folder"
          help="A remote pane shows its last listing at once, labelled with its age, until you connect. Off, nothing is kept."
          isOn={config.net.cache}
          {...rows}
        />
      )}
      {isShown(ROW_WORDS.netFind) && (
        <SwitchRow
          settingKey="net.find"
          label="List big SSH folders with find on the server"
          help="One find command instead of SFTP's many round trips: a folder of 100,000 files lists in seconds. It runs a program on the server, so it's off until you allow it; a server that won't run it lists as before."
          isOn={config.net.find}
          {...rows}
        />
      )}
      {isShown(ROW_WORDS.netPageant) && (
        <SwitchRow
          settingKey="net.pageant"
          label="Sign in to SSH servers with keys from Pageant"
          help="After the Windows OpenSSH agent's keys, the ones PuTTY's Pageant holds, starting with any the host's IdentityFile names. Pageant offers every key it holds to every server you connect to, so it's off until you allow it."
          isOn={config.net.pageant}
          {...rows}
        />
      )}
      {isShown(ROW_WORDS.cacheTrust) && (
        <NumberRow
          settingKey="cache.trust_listing_seconds"
          label="Trust a listing for"
          unit="seconds"
          help="Opens without checking the server first. 0 to always check."
          value={cache.trust_listing_seconds}
          {...rows}
        />
      )}
      {isShown(ROW_WORDS.cacheMaxAge) && (
        <NumberRow
          settingKey="cache.max_age_days"
          label="Keep unused remote files for"
          unit="days"
          help="0 for no limit."
          value={cache.max_age_days}
          {...rows}
        />
      )}
      {isShown(ROW_WORDS.cacheMaxSize) && (
        <NumberRow
          settingKey="cache.max_size_gib"
          label="Cache size for each server"
          unit="GiB"
          help="The oldest cached files go first once a server's share is full."
          value={cache.max_size_gib}
          {...rows}
        />
      )}
      {isShown(ROW_WORDS.cacheMinFree) && (
        <NumberRow
          settingKey="cache.min_free_gib"
          label="Free space to leave on the drive"
          unit="GiB"
          help="Cached files go before the drive gets this full."
          value={cache.min_free_gib}
          {...rows}
        />
      )}
      {isShown(ROW_WORDS.cacheLook) && (
        <NumberRow
          settingKey="cache.look_seconds"
          label="Clean up the cache every"
          unit="seconds"
          help="How often Files looks for cached files to remove."
          value={cache.look_seconds}
          {...rows}
        />
      )}
      {isShown(ROW_WORDS.cacheJobsKeep) && (
        <SwitchRow
          settingKey="cache.jobs_keep"
          label="Cache files that jobs download"
          help="For copies, archives and searches."
          isOn={cache.jobs_keep}
          {...rows}
        />
      )}
    </section>
  );
}
