import path from "node:path";
import { describe, expect, it } from "vitest";
import { CONTENT_SECURITY_POLICY, mimeOf, resolveAppFile } from "./appProtocol";
import { windowPreferences } from "./webPreferences";

const root = path.resolve("/srv/renderer");

describe("resolveAppFile", () => {
  it("maps the root to index.html and paths into the directory", () => {
    expect(resolveAppFile(root, "app://app/")).toBe(path.join(root, "index.html"));
    expect(resolveAppFile(root, "app://app/assets/a.js")).toBe(path.join(root, "assets", "a.js"));
  });
  it.each(["app://app/assets/..%2f..%2fsecret", "app://app/a%00b", "https://app/", "app://other/", "garbage"])("refuses %s", (url) => {
    expect(resolveAppFile(root, url)).toBeNull();
  });
  it("keeps dot segments inside the directory", () => {
    // The URL parser removes them before the path is resolved.
    for (const url of ["app://app/../secret", "app://app/%2e%2e/secret"]) {
      expect(resolveAppFile(root, url)?.startsWith(root + path.sep)).toBe(true);
    }
  });
  it("types files", () => {
    expect(mimeOf("a.js")).toContain("javascript");
    expect(mimeOf("Inter-Regular.ttf")).toBe("font/ttf");
    expect(mimeOf("a.bin")).toBe("application/octet-stream");
  });
});

describe("policy", () => {
  it("never allows the page to open its own connections or load remote code", () => {
    expect(CONTENT_SECURITY_POLICY).toContain("default-src 'none'");
    expect(CONTENT_SECURITY_POLICY).toContain("connect-src 'none'");
    expect(CONTENT_SECURITY_POLICY).not.toMatch(/unsafe-|http:|\*/);
    // https: appears once, in img-src: a message may show an https image and nothing else comes from the network.
    expect(CONTENT_SECURITY_POLICY.match(/https:/g)).toHaveLength(1);
    expect(CONTENT_SECURITY_POLICY).toContain("img-src 'self' data: https: blob:");
    // blob: is the local image of FUG-156 and only an image source.
    expect(CONTENT_SECURITY_POLICY.match(/blob:/g)).toHaveLength(1);
  });
  it("creates windows sandboxed, isolated and without Node", () => {
    expect(windowPreferences("/p.js")).toMatchObject({ sandbox: true, contextIsolation: true, nodeIntegration: false, preload: "/p.js" });
  });
});
