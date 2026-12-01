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
  // No navigation away from the app page and no extra windows (ES-04).
  win.webContents.setWindowOpenHandler(() => ({ action: "deny" }));
  win.webContents.on("will-navigate", (event) => event.preventDefault());
  win.webContents.on("will-attach-webview", (event) => event.preventDefault());
  win.once("ready-to-show", () => win.show());
  void win.loadURL(APP_URL);
  return win;
}
