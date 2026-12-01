// Electron main process: windows, the app:// protocol, the lifecycle and the
// hostlink utility process. It only hands out MessagePorts; host data never
// passes through it.
import { readFile } from "node:fs/promises";
import path from "node:path";
import { app, BrowserWindow, ipcMain, MessageChannelMain, protocol, session, utilityProcess } from "electron";
import { APP_SCHEME, CONTENT_SECURITY_POLICY, mimeOf, resolveAppFile } from "./appProtocol";
import { hardenContents, hardenSession } from "./hardening";
import { type HostlinkHandle, PortBroker } from "./portBroker";
import { createMainWindow } from "./window";

protocol.registerSchemesAsPrivileged([{ scheme: APP_SCHEME, privileges: { standard: true, secure: true, supportFetchAPI: true } }]);

// out/main/index.js, so the sibling folders are the other build outputs.
const outDir = path.join(__dirname, "..");
const rendererDir = path.join(outDir, "renderer");

let hostlink: Electron.UtilityProcess | null = null;

function ensureHostlink(): HostlinkHandle {
  if (hostlink) return hostlink;
  const child = utilityProcess.fork(path.join(__dirname, "hostlink.js"), [], {
    serviceName: "fugue-hostlink",
    env: { ...process.env, FUGUE_DESKTOP_VERSION: app.getVersion() },
  });
  child.on("exit", () => {
    // Open windows see their port close and ask for a new one; the next
    // request starts a fresh hostlink.
    if (hostlink === child) hostlink = null;
  });
  hostlink = child;
  return child;
}

const broker = new PortBroker({ hostlink: ensureHostlink, runningHostlink: () => hostlink, newChannel: () => new MessageChannelMain() });

function serveApp(): void {
  protocol.handle(APP_SCHEME, async (request) => {
    const file = resolveAppFile(rendererDir, request.url);
    if (!file) return new Response("not found", { status: 404 });
    try {
      const body = await readFile(file);
      return new Response(body, { headers: { "content-type": mimeOf(file), "content-security-policy": CONTENT_SECURITY_POLICY } });
    } catch {
      return new Response("not found", { status: 404 });
    }
  });
}

function wireIpc(): void {
  ipcMain.on("fugue:request-port", (event) => {
    const contents = event.sender;
    const win = BrowserWindow.fromWebContents(contents);
    if (!win) return;
    broker.grant(win.id, event.senderFrame, contents.mainFrame, (port) => contents.postMessage("fugue:port", null, [port]));
  });
}

function openWindow(): void {
  const win = createMainWindow(outDir);
  const id = win.id;
  win.on("closed", () => broker.release(id));
}

// Before any window exists, so no web contents is ever created unguarded.
app.on("web-contents-created", (_event, contents) => hardenContents(contents));

void app.whenReady().then(() => {
  serveApp();
  hardenSession(session.defaultSession);
  wireIpc();
  openWindow();
  app.on("activate", () => {
    if (BrowserWindow.getAllWindows().length === 0) openWindow();
  });
});

app.on("window-all-closed", () => {
  if (process.platform !== "darwin") app.quit();
});
