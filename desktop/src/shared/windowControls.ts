export type WindowPlatform = "darwin" | "linux" | "win32" | "other";

export const WINDOW_CONTROL_CHANNELS = {
  minimize: "fugue:window:minimize",
  toggleMaximize: "fugue:window:toggle-maximize",
  close: "fugue:window:close",
  isMaximized: "fugue:window:is-maximized",
  maximizedChanged: "fugue:window:maximized-changed",
  newWindow: "fugue:window:new-window",
  setUnsavedCount: "fugue:window:set-unsaved-count",
  closeRequested: "fugue:window:close-requested",
  resolveClose: "fugue:window:resolve-close",
} as const;

/** Unsaved-changes gate on window close (FE-07). Exposed on `window.fugue`. */
export interface UnsavedGateBridge {
  /** Reports how many editor buffers have unsaved changes (non-negative integer). */
  setUnsavedCount(count: number): void;
  /** Fires when a close was blocked because unsaved buffers exist; answer with `resolveClose`. */
  onCloseRequested(listener: () => void): () => void;
  /** true closes the window (continuing the normal close flow); false keeps it open. */
  resolveClose(proceed: boolean): void;
}

export interface WindowControlsBridge {
  readonly platform: WindowPlatform;
  minimize(): Promise<void>;
  toggleMaximize(): Promise<boolean>;
  close(): Promise<void>;
  isMaximized(): Promise<boolean>;
  onMaximizedChange(listener: (maximized: boolean) => void): () => void;
  newWindow(): Promise<number | null>;
}

export function normalizeWindowPlatform(platform: string): WindowPlatform {
  if (platform === "darwin" || platform === "linux" || platform === "win32") {
    return platform;
  }
  return "other";
}
