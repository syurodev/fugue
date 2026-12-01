import type { WebPreferences } from "electron";

/** The web preferences every window gets. Pinned by a test; the full hardening suite is E0b. */
export function windowPreferences(preloadFile: string): WebPreferences {
  return {
    sandbox: true,
    contextIsolation: true,
    nodeIntegration: false,
    webSecurity: true,
    allowRunningInsecureContent: false,
    preload: preloadFile,
  };
}
