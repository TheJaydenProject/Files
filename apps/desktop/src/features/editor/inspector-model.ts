import type { Inspection_Serialize } from "../../bindings";

export interface InspectorRow {
  label: string;
  value: string;
}

/** The inspector's lines (Part II: encoding guesses, word frequency, PGP armor,
 * protobuf), each saying so when nothing was found. */
export function inspectorRows(
  found: Inspection_Serialize,
  hasDescriptors: boolean,
): InspectorRow[] {
  const encodings = found.encodings
    .map(([name, share]) => `${name} ${Math.round((share ?? 0) * 100)}%`)
    .join(", ");
  const words = found.topWords.map(([word, n]) => `${word} ×${n}`).join(", ");
  const noProtobuf = hasDescriptors
    ? "Not a message of the descriptors given"
    : "No descriptors: Editor settings (Ctrl+,), Files, Protobuf descriptors";
  return [
    {
      label: "Format",
      value: found.format ?? "None that Files knows by its first bytes",
    },
    { label: "Encodings", value: encodings || "None reads it as text" },
    { label: "Words", value: words || "None" },
    { label: "PGP armor", value: found.pgpArmor ? "Yes" : "No" },
    { label: "Protobuf", value: found.protobuf ?? noProtobuf },
  ];
}
