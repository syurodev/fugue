import type { WindowPlatform } from "../../shared/windowControls";

/**
 * Quick open's key: Cmd+P on macOS, Ctrl+P elsewhere. On macOS Ctrl+P stays free for the editor's line-up binding.
 */
export function isQuickOpenKey(event: Pick<KeyboardEvent, "key" | "metaKey" | "ctrlKey" | "shiftKey" | "altKey">, platform: WindowPlatform): boolean {
  const mod = platform === "darwin" ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
  return mod && event.key.toLowerCase() === "p" && !event.shiftKey && !event.altKey;
}
