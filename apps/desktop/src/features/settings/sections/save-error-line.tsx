import type { SaveError } from "../settings-catalog";

/** "The theme didn't change: <why>", under the row whose save failed. */
export function SaveErrorLine({
  error,
  settingKey,
  what,
}: {
  error: SaveError | null;
  settingKey: string;
  /** The setting in words, starting the sentence: "The theme". */
  what: string;
}) {
  if (error?.key !== settingKey) return null;
  return (
    <p className="settings-error" role="alert">
      {what} didn't change: {error.message}
    </p>
  );
}
