// Renderer hardening of ES-04 that is not a web preference: no navigation, no
// extra windows, no webview, no permission, and nothing loaded from the
// network. The functions take the narrow shape of the Electron objects they
// use, so tests can drive them without a window.
import { APP_SCHEME } from "./appProtocol";

interface NavigationEvent {
  preventDefault(): void;
}

/** The part of Electron's WebContents the window hardening uses. */
export interface HardenableContents {
  setWindowOpenHandler(handler: () => { action: "deny" }): void;
  on(event: "will-navigate" | "will-redirect" | "will-attach-webview", listener: (event: NavigationEvent) => void): unknown;
}

/**
 * No navigation away from the page (the first load is not a navigation event),
 * no redirect, no new window, no webview. Applied to every web contents the
 * app ever creates.
 */
export function hardenContents(contents: HardenableContents): void {
  contents.setWindowOpenHandler(() => ({ action: "deny" }));
  for (const event of ["will-navigate", "will-redirect", "will-attach-webview"] as const) {
    contents.on(event, (e) => e.preventDefault());
  }
}

/** Schemes a renderer request may use: the app itself and inline data. Everything else, http(s), ws(s), ftp and file included, is cancelled. */
const ALLOWED_REQUEST_SCHEMES: ReadonlySet<string> = new Set([`${APP_SCHEME}:`, "data:", "blob:", "devtools:"]);

export function isAllowedRequestUrl(raw: string): boolean {
  try {
    return ALLOWED_REQUEST_SCHEMES.has(new URL(raw).protocol);
  } catch {
    return false;
  }
}

/** The part of Electron's Session the session hardening uses. */
export interface HardenableSession {
  setPermissionRequestHandler(handler: (contents: unknown, permission: string, callback: (granted: boolean) => void) => void): void;
  setPermissionCheckHandler(handler: () => boolean): void;
  setDevicePermissionHandler(handler: () => boolean): void;
  webRequest: {
    onBeforeRequest(listener: (details: { url: string }, callback: (response: { cancel: boolean }) => void) => void): void;
  };
}

/** Every permission is refused and every non-app request is cancelled: no remote content (ES-04). */
export function hardenSession(session: HardenableSession): void {
  session.setPermissionRequestHandler((_contents, _permission, callback) => callback(false));
  session.setPermissionCheckHandler(() => false);
  session.setDevicePermissionHandler(() => false);
  session.webRequest.onBeforeRequest((details, callback) => callback({ cancel: !isAllowedRequestUrl(details.url) }));
}
