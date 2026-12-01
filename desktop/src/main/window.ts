import { BrowserWindow } from "electron";
import { APP_URL } from "./appProtocol";
import { type WindowConfigOptions, windowBrowserOptions } from "./windowConfig";

export { type WindowConfigOptions, windowBrowserOptions } from "./windowConfig";

export function createMainWindow(outDir: string, options?: WindowConfigOptions): BrowserWindow {
  const win = new BrowserWindow(windowBrowserOptions(outDir, process.platform, options));
  // Navigation, popups and webviews are denied for every web contents by
  // hardenContents in main/index.ts (ES-04).
  win.once("ready-to-show", () => win.show());
  void win.loadURL(APP_URL);
  return win;
}
