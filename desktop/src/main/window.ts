import path from "node:path";
import { BrowserWindow } from "electron";
import { APP_URL } from "./appProtocol";
import { windowPreferences } from "./webPreferences";

export function createMainWindow(outDir: string): BrowserWindow {
  const win = new BrowserWindow({
    width: 1280,
    height: 820,
    show: false,
    webPreferences: windowPreferences(path.join(outDir, "preload", "index.js")),
  });
  // Navigation, popups and webviews are denied for every web contents by
  // hardenContents in main/index.ts (ES-04).
  win.once("ready-to-show", () => win.show());
  void win.loadURL(APP_URL);
  return win;
}
