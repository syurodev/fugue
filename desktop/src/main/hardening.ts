// Renderer hardening of ES-04 that is not a web preference: no navigation, no
// extra windows, no webview, no permission, and nothing loaded from the
// network except https images that a message shows. A link in a message opens in the system browser
// and only there. The functions take the narrow shape of the Electron objects they
// use, so tests can drive them without a window.
import { isPublicImageUrl } from "../shared/remoteImage";
import { APP_SCHEME } from "./appProtocol";

interface NavigationEvent {
  preventDefault(): void;
}

/** The part of Electron's WebContents the window hardening uses. */
export interface HardenableContents {
  setWindowOpenHandler(handler: (details: { url: string }) => { action: "deny" }): void;
  on(event: "will-navigate" | "will-redirect" | "will-attach-webview", listener: (event: NavigationEvent) => void): unknown;
}

/** Schemes a link may open in the system browser. Everything else, the app's own scheme included, is not opened. */
const EXTERNAL_SCHEMES: ReadonlySet<string> = new Set(["http:", "https:", "mailto:"]);

/** The URL to hand to the system browser, or null when it is not an http, https or mailto address. */
export function externalUrl(raw: string): string | null {
  try {
    const url = new URL(raw);
    return EXTERNAL_SCHEMES.has(url.protocol) ? url.href : null;
  } catch {
    return null;
  }
}

/**
 * No navigation away from the page (the first load is not a navigation event),
 * no redirect, no new window, no webview. A window.open to an http, https or mailto address is
 * denied as a window but handed to `openExternal` first; any other address is denied without
 * opening. Applied to every web contents the app ever creates.
 */
export function hardenContents(contents: HardenableContents, openExternal: (url: string) => void): void {
  contents.setWindowOpenHandler(({ url }) => {
    const target = externalUrl(url);
    if (target) openExternal(target);
    return { action: "deny" };
  });
  for (const event of ["will-navigate", "will-redirect", "will-attach-webview"] as const) {
    contents.on(event, (e) => e.preventDefault());
  }
}

/** Schemes a renderer request may use: the app itself and inline data. Everything else, http(s), ws(s), ftp and file included, is cancelled; the one exception is a public https image. */
const ALLOWED_REQUEST_SCHEMES: ReadonlySet<string> = new Set([`${APP_SCHEME}:`, "data:", "blob:", "devtools:"]);

export function isAllowedRequestUrl(raw: string, resourceType?: string): boolean {
  try {
    const protocol = new URL(raw).protocol;
    if (protocol === "https:" && resourceType === "image") return isPublicImageUrl(raw);
    return ALLOWED_REQUEST_SCHEMES.has(protocol);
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
    onBeforeRequest(listener: (details: { url: string; resourceType?: string }, callback: (response: { cancel: boolean }) => void) => void): void;
  };
}

/** Every permission is refused and every non-app request is cancelled, except https images (ES-04). */
export function hardenSession(session: HardenableSession): void {
  session.setPermissionRequestHandler((_contents, _permission, callback) => callback(false));
  session.setPermissionCheckHandler(() => false);
  session.setDevicePermissionHandler(() => false);
  session.webRequest.onBeforeRequest((details, callback) => callback({ cancel: !isAllowedRequestUrl(details.url, details.resourceType) }));
}
