import { useEffect, useRef, useState } from "react";

/**
 * `value`, changing at most once per `intervalMs`: the first change after a quiet spell shows at once (leading),
 * and a burst settles on its last value when the interval ends (trailing). Only the shown copy of a value that
 * changes faster than a person can read, such as a live status line a screen reader announces.
 */
export function useThrottledValue<T>(value: T, intervalMs: number, isEqual: (a: T, b: T) => boolean = Object.is): T {
  const [shown, setShown] = useState(value);
  const lastShownAt = useRef(0);
  useEffect(() => {
    if (isEqual(value, shown)) return;
    const commit = () => {
      lastShownAt.current = Date.now();
      setShown(value);
    };
    const wait = lastShownAt.current + intervalMs - Date.now();
    if (wait <= 0) {
      commit();
      return;
    }
    const timer = setTimeout(commit, wait);
    return () => clearTimeout(timer);
  }, [value, shown, intervalMs, isEqual]);
  return shown;
}
