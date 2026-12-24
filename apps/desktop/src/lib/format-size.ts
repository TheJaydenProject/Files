// File sizes as Explorer shows them (DESIGN Part II, folders.sizes): three
// significant figures in the first unit where the value is below 999.5.

const UNITS = {
  1024: ["KB", "MB", "GB", "TB"],
  1000: ["kB", "MB", "GB", "TB"],
} as const;

export function formatSize(bytes: number, base: 1024 | 1000): string {
  if (bytes < base) return bytes === 1 ? "1 byte" : `${bytes} bytes`;
  const units = UNITS[base];
  let divisor = base;
  let unit = 0;
  while (bytes / divisor >= 999.5 && unit < units.length - 1) {
    divisor *= base;
    unit++;
  }
  return `${threeFigures(bytes, divisor)} ${units[unit]}`;
}

/**
 * Rounds the scaled whole number rather than the fraction: 4,055 / 1,000 is
 * 4.0549999... as a float, but 405,500 / 1,000 is exactly 405.5, which rounds up.
 * A value that rounds up to the next figure (9.996 to 10.0) takes one decimal fewer.
 */
function threeFigures(bytes: number, divisor: number): string {
  for (const decimals of [2, 1]) {
    const scaled = Math.round((bytes * 10 ** decimals) / divisor);
    if (scaled < 1000) return (scaled / 10 ** decimals).toFixed(decimals);
  }
  return String(Math.round(bytes / divisor));
}
