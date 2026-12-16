// Renderer hardening of ES-04 that is not a web preference: no navigation, no
// extra windows, no webview, no permission, and nothing loaded from the
// network except https images that a message shows. A link in a message opens in the system browser
// and only there. The functions take the narrow shape of the Electron objects they
// use, so tests can drive them without a window.
import { isPublicImageUrl } from "../shared/remoteImage";
import { APP_SCHEME, APP_URL } from "./appProtocol";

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

/** The one permission the page is given: writing text to the clipboard, which is what every Copy button does. */
const CLIPBOARD_WRITE = "clipboard-sanitized-write";

/** True for a page the app itself served. An empty, malformed or foreign origin is not one. */
function isAppOrigin(origin: string | undefined): boolean {
  if (!origin) return false;
  try {
    // A custom scheme has the opaque origin "null" in URL, so the scheme and host are compared, not `.origin`.
    const url = new URL(origin);
    const app = new URL(APP_URL);
    return url.protocol === app.protocol && url.host === app.host;
  } catch {
    return false;
  }
}

/** True only for the clipboard write asked by the app's own page; every other permission, and every other origin, is refused. */
export function isPermissionGranted(permission: string, origin: string | undefined): boolean {
  return permission === CLIPBOARD_WRITE && isAppOrigin(origin);
}

/** The part of Electron's Session the session hardening uses. */
export interface HardenableSession {
  setPermissionRequestHandler(
    handler: (contents: unknown, permission: string, callback: (granted: boolean) => void, details: { requestingUrl?: string }) => void,
  ): void;
  setPermissionCheckHandler(handler: (contents: unknown, permission: string, requestingOrigin: string) => boolean): void;
  setDevicePermissionHandler(handler: () => boolean): void;
  webRequest: {
    onBeforeRequest(listener: (details: { url: string; resourceType?: string }, callback: (response: { cancel: boolean }) => void) => void): void;
  };
}

/**
 * Every permission is refused except the app page writing to the clipboard, and every non-app request is cancelled,
 * except https images (ES-04). Reading the clipboard stays refused: a Copy button never needs it.
 */
export function hardenSession(session: HardenableSession): void {
  session.setPermissionRequestHandler((_contents, permission, callback, details) => callback(isPermissionGranted(permission, details?.requestingUrl)));
  session.setPermissionCheckHandler((_contents, permission, requestingOrigin) => isPermissionGranted(permission, requestingOrigin));
  session.setDevicePermissionHandler(() => false);
  session.webRequest.onBeforeRequest((details, callback) => callback({ cancel: !isAllowedRequestUrl(details.url, details.resourceType) }));
}
