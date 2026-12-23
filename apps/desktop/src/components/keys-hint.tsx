/** Key sequences drawn as key caps: "Ctrl+K" becomes Ctrl + K, one cap per key. */
export function KeysHint({ keys }: { keys: readonly string[] }) {
  return (
    <span className="keys-hint">
      {keys.map((sequence) => (
        <span key={sequence} className="keys-hint-sequence">
          {sequence.split(" ").map((chord, at) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: a chord's place in its sequence never changes, and "Ctrl+K Ctrl+K" repeats a chord.
            <kbd key={`${at}:${chord}`}>{chord}</kbd>
          ))}
        </span>
      ))}
    </span>
  );
}
