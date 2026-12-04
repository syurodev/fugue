// The `app://app` protocol: the only place renderer code is loaded from
// (ES-04). Nothing remote is ever loaded.
import path from "node:path";

export const APP_SCHEME = "app";
export const APP_URL = "app://app/";

/**
 * Content-Security-Policy of every response. Scripts, workers and styles come
 * from the app itself; the page cannot open network connections of its own,
 * since all host traffic goes over the MessagePort.
 */
export const CONTENT_SECURITY_POLICY = [
  "default-src 'none'",
  "script-src 'self'",
  "worker-src 'self'",
  "style-src 'self'",
  "img-src 'self' data: https: blob:",
  "font-src 'self'",
  "connect-src 'none'",
  "base-uri 'none'",
  "form-action 'none'",
  "frame-ancestors 'none'",
].join("; ");

/**
 * Maps a request URL to a file under `rendererDir`, or null when the URL is
 * not an app URL or points outside the directory.
 */
export function resolveAppFile(rendererDir: string, requestUrl: string): string | null {
  let url: URL;
  try {
    url = new URL(requestUrl);
  } catch {
    return null;
  }
  if (url.protocol !== `${APP_SCHEME}:` || url.host !== "app") return null;
  let pathname: string;
  try {
    pathname = decodeURIComponent(url.pathname);
  } catch {
    return null;
  }
  if (pathname.includes("\0")) return null;
  const root = path.resolve(rendererDir);
  const file = path.resolve(root, `.${pathname === "/" ? "/index.html" : pathname}`);
  return file.startsWith(root + path.sep) ? file : null;
}

const MIME: Record<string, string> = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".ttf": "font/ttf",
  ".woff": "font/woff",
  ".woff2": "font/woff2",
  ".json": "application/json",
};

export function mimeOf(file: string): string {
  return MIME[path.extname(file)] ?? "application/octet-stream";
}
