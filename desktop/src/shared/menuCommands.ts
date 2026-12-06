// Commands the native application menu sends to the focused window's renderer.
// The renderer runs the same handlers as its in-app buttons and shortcuts, so
// the menu never owns behaviour. The main process only sends these values; the
// preload validates every message before the page sees it.

export type MenuLayoutPreset = "1-up" | "2-up" | "2x2";

export type MenuCommand =
  | { readonly type: "new-session" }
  | { readonly type: "close-slot" }
  | { readonly type: "open-settings" }
  | { readonly type: "toggle-sidebar" }
  | { readonly type: "layout-preset"; readonly preset: MenuLayoutPreset };

export const MENU_COMMAND_CHANNEL = "fugue:menu:command";

export interface MenuCommandsBridge {
  /** Subscribes to menu commands; returns the unsubscribe function. */
  onCommand(listener: (command: MenuCommand) => void): () => void;
}

const LAYOUT_PRESETS: readonly string[] = ["1-up", "2-up", "2x2"];

/** Narrows an untrusted IPC payload to a known command, or returns null. */
export function parseMenuCommand(value: unknown): MenuCommand | null {
  if (typeof value !== "object" || value === null) return null;
  const { type, preset } = value as { type?: unknown; preset?: unknown };
  switch (type) {
    case "new-session":
    case "close-slot":
    case "open-settings":
    case "toggle-sidebar":
      return { type };
    case "layout-preset":
      return typeof preset === "string" && LAYOUT_PRESETS.includes(preset) ? { type, preset: preset as MenuLayoutPreset } : null;
    default:
      return null;
  }
}
