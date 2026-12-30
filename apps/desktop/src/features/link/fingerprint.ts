/** A Link fingerprint in groups of four characters, so it reads aloud and compares at a
 * glance (Settings, Link and the consent question show it this way). */
export function groupedFingerprint(fingerprint: string): string {
  return fingerprint.match(/.{1,4}/g)?.join(" ") ?? "";
}
