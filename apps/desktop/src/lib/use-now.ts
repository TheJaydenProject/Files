import { useEffect, useState } from "react";

/**
 * The current time for relative dates ("Today", "Yesterday"), refreshed every minute.
 * Reading the clock during render would be impure: the React Compiler caches it once,
 * so dates would stay as they were when Files started (final review I-3).
 */
export function useNow(everyMs = 60_000): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), everyMs);
    return () => clearInterval(timer);
  }, [everyMs]);
  return now;
}
