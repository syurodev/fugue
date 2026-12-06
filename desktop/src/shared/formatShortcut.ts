import type { WindowPlatform } from "./windowControls";

export interface ShortcutSpec {
  /** Cmd on macOS, Ctrl elsewhere. */
  readonly mod?: boolean;
  readonly shift?: boolean;
  readonly alt?: boolean;
  /** The key as typed: a letter, a symbol, or `Enter`. */
  readonly key: string;
}

const MAC_KEYS: Readonly<Record<string, string>> = { Enter: "↵" };

/** `⌘⇧N` on macOS, `Ctrl+Shift+N` on Linux and Windows. */
export function formatShortcut(platform: WindowPlatform, spec: ShortcutSpec): string {
  const key = spec.key.length === 1 ? spec.key.toUpperCase() : spec.key;
  if (platform === "darwin") {
    // Apple order: Option, Shift, Command.
    return `${spec.alt ? "⌥" : ""}${spec.shift ? "⇧" : ""}${spec.mod ? "⌘" : ""}${MAC_KEYS[key] ?? key}`;
  }
  return [spec.mod ? "Ctrl" : "", spec.alt ? "Alt" : "", spec.shift ? "Shift" : "", key].filter(Boolean).join("+");
}
