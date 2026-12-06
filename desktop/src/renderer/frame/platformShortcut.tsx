import { createContext, useCallback, useContext } from "react";
import { formatShortcut, type ShortcutSpec } from "../../shared/formatShortcut";
import type { WindowPlatform } from "../../shared/windowControls";

/** The platform the frame renders for; shortcut hints follow it. */
export const PlatformContext = createContext<WindowPlatform>("linux");

/** Formats a shortcut hint for the frame's platform. */
export function useShortcutLabel(): (spec: ShortcutSpec) => string {
  const platform = useContext(PlatformContext);
  return useCallback((spec) => formatShortcut(platform, spec), [platform]);
}
