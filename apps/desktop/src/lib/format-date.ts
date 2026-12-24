// Modified dates in the details view (DESIGN Part II): relative words for the last
// week, then the day and month, then the year.

const DAY_MS = 86_400_000;

interface Parts {
  year: number;
  month: number;
  day: number;
  weekday: string;
  monthName: string;
  time: string;
}

// Formatters are slow to build and a screen of rows asks for 60 dates per frame.
const formatters = new Map<string, Intl.DateTimeFormat>();

function formatterFor(timeZone: string | undefined): Intl.DateTimeFormat {
  const key = timeZone ?? "";
  let formatter = formatters.get(key);
  if (formatter === undefined) {
    formatter = new Intl.DateTimeFormat("en-GB", {
      timeZone,
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      weekday: "short",
      hour: "2-digit",
      minute: "2-digit",
      hourCycle: "h23",
    });
    formatters.set(key, formatter);
  }
  return formatter;
}

const MONTHS = [
  "Jan",
  "Feb",
  "Mar",
  "Apr",
  "May",
  "Jun",
  "Jul",
  "Aug",
  "Sep",
  "Oct",
  "Nov",
  "Dec",
];

function partsOf(ms: number, timeZone: string | undefined): Parts {
  const values: Record<string, string> = {};
  for (const p of formatterFor(timeZone).formatToParts(ms)) {
    values[p.type] = p.value;
  }
  const month = Number(values.month);
  return {
    year: Number(values.year),
    month,
    day: Number(values.day),
    weekday: values.weekday ?? "",
    monthName: MONTHS[month - 1] ?? "",
    time: `${values.hour}:${values.minute}`,
  };
}

function dayNumber(p: Parts): number {
  return Date.UTC(p.year, p.month - 1, p.day) / DAY_MS;
}

/** Days are counted in `timeZone` (the user's own when left out). */
export function formatDate(
  unixMs: number,
  nowMs: number,
  mode: "relative" | "date",
  timeZone?: string,
): string {
  const at = partsOf(unixMs, timeZone);
  if (mode === "date") {
    const pad = (n: number) => String(n).padStart(2, "0");
    return `${at.year}-${pad(at.month)}-${pad(at.day)} ${at.time}`;
  }
  const now = partsOf(nowMs, timeZone);
  const daysAgo = dayNumber(now) - dayNumber(at);
  if (daysAgo === 0) return `Today ${at.time}`;
  if (daysAgo === 1) return `Yesterday ${at.time}`;
  if (daysAgo > 1 && daysAgo <= 6) return `${at.weekday} ${at.time}`;
  if (at.year === now.year) return `${at.day} ${at.monthName} ${at.time}`;
  return `${at.day} ${at.monthName} ${at.year}`;
}
