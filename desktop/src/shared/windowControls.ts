export type WindowPlatform = "darwin" | "linux" | "win32" | "other";

export const WINDOW_CONTROL_CHANNELS = {
  minimize: "fugue:window:minimize",
  toggleMaximize: "fugue:window:toggle-maximize",
  close: "fugue:window:close",
  isMaximized: "fugue:window:is-maximized",
  maximizedChanged: "fugue:window:maximized-changed",
  newWindow: "fugue:window:new-window",
} as const;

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
