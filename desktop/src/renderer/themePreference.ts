// Applies the theme mode of the app preferences to the page, and follows the
// operating system while the mode is `system` (FUG-148). Where the page cannot
// tell what the system prefers, `system` reads as light.

import { useEffect, useState } from "react";
import { applyThemeMode } from "../kit";
import { resolveThemeMode, usePreferences } from "./data";

const QUERY = "(prefers-color-scheme: dark)";

function systemPrefersDark(): boolean | undefined {
  return typeof window === "undefined" ? undefined : window.matchMedia?.(QUERY).matches;
}

/** Call below the host data provider, once the connection is up. */
export function useThemePreference(enabled: boolean): void {
  const prefs = usePreferences(enabled);
  const [dark, setDark] = useState(systemPrefersDark);
  useEffect(() => {
    const query = typeof window === "undefined" ? undefined : window.matchMedia?.(QUERY);
    if (!query) return;
    const onChange = () => setDark(query.matches);
    query.addEventListener("change", onChange);
    return () => query.removeEventListener("change", onChange);
  }, []);
  const mode = prefs.data?.themeMode;
  useEffect(() => {
    if (mode !== undefined) applyThemeMode(resolveThemeMode(mode, dark));
  }, [mode, dark]);
}
