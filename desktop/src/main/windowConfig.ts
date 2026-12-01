import path from "node:path";
import type { BrowserWindowConstructorOptions } from "electron";
import { windowPreferences } from "./webPreferences";

export interface WindowConfigOptions {
  readonly width?: number;
  readonly height?: number;
  readonly minWidth?: number;
  readonly minHeight?: number;
  readonly x?: number;
  readonly y?: number;
}

const DEFAULT_WINDOW_WIDTH = 1280;
const DEFAULT_WINDOW_HEIGHT = 820;
const MIN_WINDOW_WIDTH = 720;
const MIN_WINDOW_HEIGHT = 520;
const MAC_TRAFFIC_LIGHT_POSITION = { x: 14, y: 10 } as const;

/**
 * Computes platform-specific BrowserWindow options (desktop-app §5.3, DA-10):
 * - macOS keeps native traffic lights inside a hiddenInset title bar.
 * - Linux (Wayland/X11) and other platforms use a frameless window with custom CSD controls.
 */
export function windowBrowserOptions(
  outDir: string,
  platform: NodeJS.Platform = process.platform,
  options: WindowConfigOptions = {},
): BrowserWindowConstructorOptions {
  const isMac = platform === "darwin";
  return {
    width: options.width ?? DEFAULT_WINDOW_WIDTH,
    height: options.height ?? DEFAULT_WINDOW_HEIGHT,
    minWidth: options.minWidth ?? MIN_WINDOW_WIDTH,
    minHeight: options.minHeight ?? MIN_WINDOW_HEIGHT,
    ...(options.x !== undefined ? { x: options.x } : {}),
    ...(options.y !== undefined ? { y: options.y } : {}),
    show: false,
    ...(isMac
      ? {
          titleBarStyle: "hiddenInset" as const,
          trafficLightPosition: MAC_TRAFFIC_LIGHT_POSITION,
        }
      : {
          frame: false,
        }),
    webPreferences: windowPreferences(path.join(outDir, "preload", "index.js")),
  };
}
