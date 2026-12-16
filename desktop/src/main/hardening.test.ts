// ES-E06: the renderer hardening of ES-04 and the packaging that backs it.
import fs from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { CONTENT_SECURITY_POLICY } from "./appProtocol";
import {
  externalUrl,
  type HardenableContents,
  type HardenableSession,
  hardenContents,
  hardenSession,
  isAllowedRequestUrl,
  isPermissionGranted,
} from "./hardening";
import { windowPreferences } from "./webPreferences";

describe("web preferences", () => {
  it("pins sandbox, isolation, no Node and web security", () => {
    expect(windowPreferences("/p.js")).toEqual({
      sandbox: true,
      contextIsolation: true,
      nodeIntegration: false,
      webSecurity: true,
      allowRunningInsecureContent: false,
      preload: "/p.js",
    });
  });
  it("never turns on a Node or remote-content switch", () => {
    const prefs = windowPreferences("/p.js") as Record<string, unknown>;
    for (const key of ["nodeIntegrationInWorker", "nodeIntegrationInSubFrames", "webviewTag", "enableRemoteModule", "experimentalFeatures"]) {
      expect(prefs[key]).toBeUndefined();
    }
  });
});

describe("content security policy", () => {
  const directives = new Map(CONTENT_SECURITY_POLICY.split("; ").map((d) => [d.split(" ")[0], d.split(" ").slice(1)]));
  it("denies by default and allows only the app's own code and styles", () => {
    expect(directives.get("default-src")).toEqual(["'none'"]);
    expect(directives.get("script-src")).toEqual(["'self'"]);
    expect(directives.get("worker-src")).toEqual(["'self'"]);
    expect(directives.get("style-src")).toEqual(["'self'"]);
  });
  it("cannot open a connection, frame, form or base of its own", () => {
    expect(directives.get("connect-src")).toEqual(["'none'"]);
    expect(directives.get("base-uri")).toEqual(["'none'"]);
    expect(directives.get("form-action")).toEqual(["'none'"]);
    expect(directives.get("frame-ancestors")).toEqual(["'none'"]);
    expect(directives.has("frame-src")).toBe(false); // falls back to default-src 'none'
  });
  it("has no unsafe source, wildcard or remote scheme", () => {
    expect(CONTENT_SECURITY_POLICY).not.toMatch(/unsafe-|\*|http:|wss?:/);
  });
  it("lets only images come over https, or from a blob made by the page", () => {
    expect(directives.get("img-src")).toEqual(["'self'", "data:", "https:", "blob:"]);
    for (const [name, sources] of directives) {
      if (name !== "img-src") {
        expect(sources).not.toContain("https:");
        expect(sources).not.toContain("blob:");
      }
    }
  });
});

function fakeContents() {
  const listeners = new Map<string, (e: { preventDefault(): void }) => void>();
  let openHandler: ((details: { url: string }) => { action: string }) | undefined;
  const contents: HardenableContents = {
    setWindowOpenHandler: (h) => {
      openHandler = h;
    },
    on: (event, listener) => {
      listeners.set(event, listener);
    },
  };
  const fire = (event: string) => {
    let prevented = false;
    listeners.get(event)?.({ preventDefault: () => (prevented = true) });
    return prevented;
  };
  return { contents, fire, open: (url = "https://example.com/") => openHandler?.({ url }), events: () => [...listeners.keys()].sort() };
}

describe("window hardening", () => {
  it("blocks navigation, redirects and webview attach", () => {
    const f = fakeContents();
    hardenContents(f.contents, () => undefined);
    expect(f.events()).toEqual(["will-attach-webview", "will-navigate", "will-redirect"]);
    for (const event of f.events()) expect(f.fire(event)).toBe(true);
  });
  it("never opens a window: every window.open is denied", () => {
    const f = fakeContents();
    hardenContents(f.contents, () => undefined);
    for (const url of ["https://example.com/", "mailto:a@b.test", "javascript:alert(1)", "app://app/"]) expect(f.open(url)).toEqual({ action: "deny" });
  });
  it("hands an https, http or mailto address to the system browser, then still denies the window", () => {
    const opened: string[] = [];
    const f = fakeContents();
    hardenContents(f.contents, (url) => opened.push(url));
    expect(f.open("https://example.com/a?b=1")).toEqual({ action: "deny" });
    f.open("http://example.com/");
    f.open("mailto:dev@example.com");
    expect(opened).toEqual(["https://example.com/a?b=1", "http://example.com/", "mailto:dev@example.com"]);
  });
  it.each([
    "file:///etc/passwd",
    "javascript:alert(1)",
    "data:text/html,<script>1</script>",
    "app://app/index.html",
    "vscode://file/x",
    "custom-scheme://x",
    "ftp://example.com/",
    "not a url",
    "",
  ])("does not open %s", (url) => {
    const opened: string[] = [];
    const f = fakeContents();
    hardenContents(f.contents, (u) => opened.push(u));
    expect(f.open(url)).toEqual({ action: "deny" });
    expect(opened).toEqual([]);
  });
  it("the window itself never navigates, whatever the link", () => {
    const f = fakeContents();
    hardenContents(f.contents, () => undefined);
    expect(f.fire("will-navigate")).toBe(true);
    expect(f.fire("will-redirect")).toBe(true);
  });
  it("normalizes what it opens", () => {
    expect(externalUrl("https://EXAMPLE.com")).toBe("https://example.com/");
    expect(externalUrl("javascript:1")).toBeNull();
  });
});

function fakeSession() {
  let request: ((c: unknown, p: string, cb: (g: boolean) => void, d: { requestingUrl?: string }) => void) | undefined;
  let check: ((c: unknown, p: string, origin: string) => boolean) | undefined;
  let device: (() => boolean) | undefined;
  let before: ((d: { url: string; resourceType?: string }, cb: (r: { cancel: boolean }) => void) => void) | undefined;
  const session: HardenableSession = {
    setPermissionRequestHandler: (h) => {
      request = h;
    },
    setPermissionCheckHandler: (h) => {
      check = h;
    },
    setDevicePermissionHandler: (h) => {
      device = h;
    },
    webRequest: {
      onBeforeRequest: (l) => {
        before = l;
      },
    },
  };
  const cancelled = (url: string, resourceType?: string) => {
    let result: boolean | undefined;
    before?.({ url, resourceType }, (r) => (result = r.cancel));
    return result;
  };
  const requested = (permission: string, requestingUrl?: string) => {
    let result: boolean | undefined;
    request?.(null, permission, (g) => (result = g), { requestingUrl });
    return result;
  };
  const checked = (permission: string, origin: string) => check?.(null, permission, origin);
  return { session, requested, checked, device: () => device?.(), cancelled };
}

describe("session hardening", () => {
  it("refuses every permission request and check but the app page writing to the clipboard", () => {
    const f = fakeSession();
    hardenSession(f.session);
    for (const permission of ["media", "geolocation", "notifications", "clipboard-read", "midi", "openExternal", "hid", "usb"]) {
      expect(f.requested(permission, "app://app/")).toBe(false);
      expect(f.checked(permission, "app://app")).toBe(false);
    }
    expect(f.device()).toBe(false);
  });
  it("lets the app page write to the clipboard in both handlers", () => {
    const f = fakeSession();
    hardenSession(f.session);
    expect(f.requested("clipboard-sanitized-write", "app://app/index.html")).toBe(true);
    expect(f.checked("clipboard-sanitized-write", "app://app")).toBe(true);
  });
  it.each(["https://example.com", "http://localhost:5173", "file:///tmp/x.html", "other://app", "app://other", "null", "not a url", ""])(
    "refuses a clipboard write asked from %j",
    (origin) => {
      const f = fakeSession();
      hardenSession(f.session);
      expect(f.requested("clipboard-sanitized-write", origin)).toBe(false);
      expect(f.checked("clipboard-sanitized-write", origin)).toBe(false);
      expect(isPermissionGranted("clipboard-sanitized-write", origin)).toBe(false);
    },
  );
  it("refuses a clipboard write that names no origin", () => {
    const f = fakeSession();
    hardenSession(f.session);
    expect(f.requested("clipboard-sanitized-write")).toBe(false);
  });
  it.each([
    "http://example.com/",
    "https://example.com/x.js",
    "ws://127.0.0.1:1/",
    "wss://example.com/",
    "ftp://example.com/",
    "file:///etc/passwd",
    "chrome://gpu",
    "not a url",
    "",
  ])("cancels the request to %s", (url) => {
    const f = fakeSession();
    hardenSession(f.session);
    expect(f.cancelled(url)).toBe(true);
  });
  it("lets a public https image through, cancels private/loopback https images, and blocks non-image https", () => {
    const f = fakeSession();
    hardenSession(f.session);
    expect(f.cancelled("https://example.com/p.png", "image")).toBe(false);
    expect(f.cancelled("https://1.1.1.1/p.png", "image")).toBe(false);
    for (const type of ["script", "xhr", "mainFrame", "subFrame", "stylesheet", "font", "media", "other"])
      expect(f.cancelled("https://example.com/p.png", type)).toBe(true);
    expect(f.cancelled("http://example.com/p.png", "image")).toBe(true);
    expect(isAllowedRequestUrl("https://example.com/p.png", "image")).toBe(true);

    for (const privateUrl of ["https://192.168.1.1/p.png", "https://[::1]/p.png", "https://localhost/p.png", "https://2130706433/p.png"]) {
      expect(f.cancelled(privateUrl, "image")).toBe(true);
      expect(isAllowedRequestUrl(privateUrl, "image")).toBe(false);
    }
  });
  it.each(["app://app/", "app://app/assets/index.js", "data:image/png;base64,AAAA", "blob:app://app/1", "devtools://devtools/bundled/x.js"])(
    "lets %s through",
    (url) => {
      const f = fakeSession();
      hardenSession(f.session);
      expect(f.cancelled(url)).toBe(false);
      expect(isAllowedRequestUrl(url)).toBe(true);
    },
  );
});

// The packaging config: Fuses flipped at pack time, and the .deb after-install script.
const root = path.resolve(__dirname, "../..");
const builderYml = fs.readFileSync(path.join(root, "electron-builder.yml"), "utf8");

/** The `key: value` lines of one top-level block of the flat YAML file. */
function block(name: string): Record<string, string> {
  const lines = builderYml.split("\n");
  const start = lines.indexOf(`${name}:`);
  expect(start, `${name} block`).toBeGreaterThanOrEqual(0);
  const out: Record<string, string> = {};
  for (const line of lines.slice(start + 1)) {
    const m = /^ {2}([A-Za-z]+): *(.*?) *(#.*)?$/.exec(line);
    if (!m) {
      if (line.trim() === "" || line.trim().startsWith("#")) continue;
      break;
    }
    out[m[1] as string] = m[2] as string;
  }
  return out;
}

describe("Electron Fuses (ES-04, ES-E06)", () => {
  it("turns off the Node entry points and turns on integrity and cookie encryption", () => {
    expect(block("electronFuses")).toMatchObject({
      runAsNode: "false",
      enableNodeOptionsEnvironmentVariable: "false",
      enableNodeCliInspectArguments: "false",
      enableEmbeddedAsarIntegrityValidation: "true",
      onlyLoadAppFromAsar: "true",
      enableCookieEncryption: "true",
      grantFileProtocolExtraPrivileges: "false",
    });
  });
  it("packs the app into an asar", () => {
    expect(builderYml).toMatch(/^asar: true$/m);
  });
  it("ships the fugue host binary in extraResources (desktop-shell section 6)", () => {
    expect(builderYml).toMatch(/^extraResources:\n {2}- from: \.\.\/bin\/fugue\n {4}to: fugue$/m);
  });
});

describe("the .deb after-install script (ES-05, desktop-shell section 6)", () => {
  const script = fs.readFileSync(path.join(root, "build/linux/postinst.sh"), "utf8");
  it("is the configured afterInstall and is executable", () => {
    expect(block("deb").afterInstall).toBe("build/linux/postinst.sh");
    expect(fs.statSync(path.join(root, "build/linux/postinst.sh")).mode & 0o111).not.toBe(0);
  });
  it("makes chrome-sandbox root-owned with mode 4755 and fails the install otherwise", () => {
    expect(script).toMatch(/^set -e$/m);
    expect(script).toMatch(/^chown root:root "\$APP_DIR\/chrome-sandbox"$/m);
    expect(script).toMatch(/^chmod 4755 "\$APP_DIR\/chrome-sandbox"$/m);
    expect(script).not.toMatch(/chrome-sandbox.*\|\| true/);
  });
  it("never uses --no-sandbox", () => {
    expect(script).not.toContain("--no-sandbox");
    expect(builderYml).not.toContain("--no-sandbox");
  });
});
